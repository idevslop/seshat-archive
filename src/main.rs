#![windows_subsystem = "windows"]

mod browser;
mod catalog;
mod downloader;
mod ledger;
mod manifest;
mod model;
mod player;
mod power;
mod update;
mod video;
mod watch_state;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Margin, OpenUrl, Pos2, Rect, RichText,
    ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Theme, Ui, Vec2,
};
use model::{Catalog, Channel, ImageSource, Post, PostKind};
use player::PlayerKind;
use watch_state::WatchState;

const ACCENT: Color32 = Color32::from_rgb(235, 235, 235);
const ACCENT_OPTIONS: &[(&str, &str, [u8; 3])] = &[
    ("white", "White", [235, 235, 235]),
    ("gold", "Gold", [212, 175, 55]),
    ("amber", "Amber", [224, 159, 62]),
    ("copper", "Copper", [196, 112, 79]),
    ("crimson", "Crimson", [198, 79, 96]),
    ("emerald", "Emerald", [94, 171, 124]),
    ("teal", "Teal", [74, 164, 161]),
    ("nile", "Nile Blue", [91, 148, 190]),
    ("violet", "Amethyst", [152, 124, 207]),
    ("sand", "Sand", [205, 185, 148]),
];
const DARK_BG: Color32 = Color32::from_rgb(15, 15, 15);
const DARK_SURFACE: Color32 = Color32::from_rgb(33, 33, 33);
const DARK_SURFACE_2: Color32 = Color32::from_rgb(42, 42, 42);
const DEFAULT_DATA_DIR: &str = r"C:\Patreon";

static PROCESS_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static BENCH_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
static FIRST_FRAME_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ARCHIVE_FRAME_DONE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn bench_enabled() -> bool {
    *BENCH_ENABLED.get_or_init(|| std::env::var_os("SESHAT_BENCH").is_some())
}

pub(crate) fn bench_write(name: &str, contents: &str) {
    if !bench_enabled() {
        return;
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        let folder = PathBuf::from(app_data).join("SeshatArchive");
        let _ = fs::create_dir_all(&folder);
        let _ = fs::write(folder.join(name), contents);
    }
}

struct BenchFrame {
    first: bool,
    archive: bool,
    started: Instant,
}

impl BenchFrame {
    fn start(archive_ready: bool) -> Self {
        let enabled = bench_enabled();
        let first = enabled && !FIRST_FRAME_DONE.swap(true, std::sync::atomic::Ordering::Relaxed);
        let archive = enabled
            && archive_ready
            && !ARCHIVE_FRAME_DONE.swap(true, std::sync::atomic::Ordering::Relaxed);
        Self {
            first,
            archive,
            started: Instant::now(),
        }
    }
}

impl Drop for BenchFrame {
    fn drop(&mut self) {
        if !self.first && !self.archive {
            return;
        }
        let total_ms = PROCESS_START
            .get()
            .map(|start| start.elapsed().as_millis())
            .unwrap_or(0);
        let frame_ms = self.started.elapsed().as_millis();
        let contents = format!("total_ms={total_ms}\nframe_ms={frame_ms}\n");
        if self.first {
            bench_write("bench-first-frame.txt", &contents);
        }
        if self.archive {
            bench_write("bench-archive-frame.txt", &contents);
        }
    }
}

fn write_ready_marker() {
    if std::env::var_os("SESHAT_BENCH").is_none() {
        return;
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        let folder = PathBuf::from(app_data).join("SeshatArchive");
        let _ = fs::create_dir_all(&folder);
        let elapsed = PROCESS_START
            .get()
            .map(|start| start.elapsed().as_millis())
            .unwrap_or(0);
        let _ = fs::write(folder.join("bench-ready.txt"), elapsed.to_string());
    }
}

fn accent_color(name: &str) -> Color32 {
    ACCENT_OPTIONS
        .iter()
        .find(|(key, _, _)| *key == name)
        .map(|(_, _, rgb)| Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
        .unwrap_or(ACCENT)
}

fn accent_label(name: &str) -> &str {
    ACCENT_OPTIONS
        .iter()
        .find(|(key, _, _)| *key == name)
        .map(|(_, label, _)| *label)
        .unwrap_or("White")
}

#[derive(Default)]
struct StoredSettings {
    data_dir: Option<PathBuf>,
    theme: Option<String>,
    accent: Option<String>,
    player: Option<String>,
    archival: Vec<String>,
    auto_update: Vec<String>,
    resume_playback: Option<bool>,
    archive_format: Option<String>,
    tour_completed: Option<bool>,
}

fn settings_path() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        PathBuf::from(app_data)
            .join("SeshatArchive")
            .join("settings.json")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("settings.json")
    }
}

fn load_settings() -> StoredSettings {
    let Ok(text) = fs::read_to_string(settings_path()) else {
        return StoredSettings::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return StoredSettings::default();
    };
    StoredSettings {
        data_dir: value
            .get("data_dir")
            .and_then(|value| value.as_str())
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from),
        theme: value
            .get("theme")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        accent: value
            .get("accent")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        player: value
            .get("player")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        archival: value
            .get("archival_channels")
            .and_then(|value| value.as_array())
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        auto_update: value
            .get("auto_update_channels")
            .and_then(|value| value.as_array())
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        resume_playback: value
            .get("resume_playback")
            .and_then(|value| value.as_bool()),
        archive_format: value
            .get("archive_format")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        tour_completed: value
            .get("tour_completed")
            .and_then(|value| value.as_bool()),
    }
}

fn save_settings(
    path: &PathBuf,
    dark: bool,
    accent: &str,
    player: &str,
    archival: &HashSet<String>,
    auto_update: &HashSet<String>,
    resume_playback: bool,
    archive_format: downloader::ArchiveFormat,
    tour_completed: bool,
) -> Result<(), String> {
    let settings = settings_path();
    if let Some(parent) = settings.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create settings folder: {error}"))?;
    }
    let archival = archival.iter().cloned().collect::<Vec<_>>();
    let auto_update = auto_update.iter().cloned().collect::<Vec<_>>();
    let body = serde_json::json!({
        "data_dir": path.to_string_lossy(),
        "theme": if dark { "dark" } else { "light" },
        "accent": accent,
        "player": player,
        "archival_channels": archival,
        "auto_update_channels": auto_update,
        "resume_playback": resume_playback,
        "archive_format": archive_format.key(),
        "tour_completed": tour_completed,
    });
    fs::write(
        settings,
        serde_json::to_vec_pretty(&body).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("Could not save settings: {error}"))
}

fn settings_header(ui: &mut Ui, tab: SettingsTab, _visuals: &egui::Visuals) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 96.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 13.0, Color32::from_rgb(22, 22, 22));
    painter.circle_filled(
        Pos2::new(rect.right() - 58.0, rect.top() + 2.0),
        106.0,
        Color32::from_white_alpha(10),
    );
    painter.circle_filled(
        Pos2::new(rect.left() + 24.0, rect.bottom() + 20.0),
        78.0,
        Color32::from_white_alpha(6),
    );
    painter.rect_stroke(
        rect,
        13.0,
        Stroke::new(1.0, Color32::from_white_alpha(18)),
        StrokeKind::Inside,
    );

    let icon_center = Pos2::new(rect.left() + 48.0, rect.center().y);
    painter.circle_filled(icon_center, 30.0, Color32::from_white_alpha(18));
    let icon_color = Color32::from_white_alpha(230);
    let stroke = Stroke::new(1.6, icon_color);
    match tab {
        SettingsTab::Library => {
            let folder = Rect::from_center_size(icon_center, Vec2::new(24.0, 17.0));
            painter.rect_stroke(folder, 3.0, stroke, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(folder.left() + 4.0, folder.center().y),
                    Pos2::new(folder.right() - 4.0, folder.center().y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(folder.left() + 4.0, folder.center().y + 5.0),
                    Pos2::new(folder.right() - 8.0, folder.center().y + 5.0),
                ],
                stroke,
            );
        }
        SettingsTab::Appearance => {
            painter.circle_stroke(icon_center, 9.0, stroke);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::TAU / 8.0;
                let direction = Vec2::new(angle.cos(), angle.sin());
                painter.line_segment(
                    [
                        icon_center + direction * 13.0,
                        icon_center + direction * 16.5,
                    ],
                    Stroke::new(1.5, icon_color),
                );
            }
        }
        SettingsTab::Playback => {
            painter.circle_stroke(icon_center, 13.0, stroke);
            painter.add(Shape::convex_polygon(
                vec![
                    icon_center + Vec2::new(-4.0, -7.0),
                    icon_center + Vec2::new(8.0, 0.0),
                    icon_center + Vec2::new(-4.0, 7.0),
                ],
                icon_color,
                Stroke::NONE,
            ));
        }
        SettingsTab::Cache => {
            for offset in [-7.0, 0.0, 7.0] {
                painter.rect_filled(
                    Rect::from_center_size(
                        icon_center + Vec2::new(0.0, offset),
                        Vec2::new(24.0, 4.0),
                    ),
                    2.0,
                    icon_color,
                );
            }
        }
        SettingsTab::Health => {
            painter.circle_stroke(icon_center, 13.0, stroke);
            painter.line_segment(
                [
                    icon_center + Vec2::new(-7.0, 0.0),
                    icon_center + Vec2::new(-1.0, 6.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    icon_center + Vec2::new(-1.0, 6.0),
                    icon_center + Vec2::new(8.0, -7.0),
                ],
                stroke,
            );
        }
        SettingsTab::About => {
            painter.circle_stroke(icon_center, 13.0, stroke);
            painter.circle_filled(icon_center + Vec2::new(0.0, -6.0), 1.3, icon_color);
            painter.line_segment(
                [
                    icon_center + Vec2::new(0.0, -1.0),
                    icon_center + Vec2::new(0.0, 7.0),
                ],
                stroke,
            );
        }
    }

    let text_x = rect.left() + 90.0;
    painter.text(
        Pos2::new(text_x, rect.center().y - 12.0),
        Align2::LEFT_CENTER,
        tab.label(),
        FontId::proportional(22.0),
        Color32::WHITE,
    );
    painter.text(
        Pos2::new(text_x, rect.center().y + 15.0),
        Align2::LEFT_CENTER,
        settings_subtitle(tab),
        FontId::proportional(11.5),
        Color32::from_white_alpha(170),
    );
}

fn settings_subtitle(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::Library => "Folders, channels, and the archive source",
        SettingsTab::Appearance => "Theme and accent color",
        SettingsTab::Playback => "Archive format, external player, and resume behavior",
        SettingsTab::Cache => "Artwork storage and cleanup",
        SettingsTab::Health => "Verification, failures, and diagnostics",
        SettingsTab::About => "Version, library statistics, and project notes",
    }
}

fn open_in_explorer(path: &Path) {
    if !path.exists() {
        return;
    }
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

fn settings_path_box(ui: &mut Ui, visuals: &egui::Visuals, path: &str) {
    Frame::NONE
        .fill(visuals.widgets.inactive.bg_fill)
        .corner_radius(9.0)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(path).monospace().size(12.5)).wrap());
        });
}

fn player_preference_label(preference: &str) -> &str {
    match preference {
        "embedded" => "In-app player",
        "mpv" => "mpv",
        "ffplay" => "ffplay",
        "vlc" => "VLC",
        _ => "Auto detect",
    }
}

fn open_folder(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

fn directory_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                directory_size(&path)
            } else {
                entry.metadata().map(|metadata| metadata.len()).unwrap_or(0)
            }
        })
        .sum()
}

fn start_catalog_load(data_dir: PathBuf, cache_dir: PathBuf) -> Receiver<Result<Catalog, String>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let started = Instant::now();
        downloader::cleanup_placeholders(&data_dir);
        let result = catalog::load_catalog(&data_dir, &cache_dir);
        bench_write(
            "bench-catalog.txt",
            &format!("catalog_ms={}\n", started.elapsed().as_millis()),
        );
        let _ = sender.send(result);
    });
    receiver
}

fn start_directory_size_check(path: PathBuf) -> Receiver<u64> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(directory_size(&path));
    });
    receiver
}

fn clear_cached_images(cache_dir: &Path) -> Result<(), String> {
    let entries =
        fs::read_dir(cache_dir).map_err(|error| format!("Could not read cache folder: {error}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if ["thumb_", "poster_", "remote_", "display_", "banner_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            fs::remove_file(&path)
                .map_err(|error| format!("Could not remove {}: {error}", path.display()))?;
        }
    }
    Ok(())
}

fn clear_resume_history(cache_dir: &Path) -> Result<(), String> {
    let watch_later = cache_dir.join("watch-later");
    if watch_later.exists() {
        fs::remove_dir_all(&watch_later)
            .map_err(|error| format!("Could not clear resume history: {error}"))?;
    }
    fs::create_dir_all(&watch_later)
        .map_err(|error| format!("Could not recreate watch-later folder: {error}"))?;
    Ok(())
}

fn main() -> eframe::Result<()> {
    PROCESS_START.get_or_init(Instant::now);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([1060.0, 680.0])
            .with_maximized(false)
            .with_decorations(false)
            .with_title("Seshat Archive"),
        ..Default::default()
    };
    eframe::run_native(
        "Seshat Archive",
        options,
        Box::new(|cc| Ok(Box::new(SeshatApp::new(cc)))),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum View {
    Home,
    Channels,
    Bookmarks,
    History,
    Channel(String),
    Watch(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Category {
    label: String,
    needle: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Videos,
    Images,
    Text,
    Category(Category),
}

impl Filter {
    fn fixed() -> [Self; 4] {
        [Self::All, Self::Videos, Self::Images, Self::Text]
    }

    fn label(&self) -> &str {
        match self {
            Self::All => "All",
            Self::Videos => "Videos",
            Self::Images => "Images",
            Self::Text => "Text posts",
            Self::Category(category) => &category.label,
        }
    }

    fn matches(&self, post: &Post) -> bool {
        match self {
            Self::All => true,
            Self::Videos => post.has_video(),
            Self::Images => post.kind == PostKind::Image,
            Self::Text => post.kind == PostKind::Text,
            Self::Category(category) => post.search_text.contains(&category.needle),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Newest,
    Oldest,
    Longest,
}

struct PostFilterCache {
    channel: Option<String>,
    filter: Filter,
    sort: Sort,
    search: String,
    indices: Vec<usize>,
}

struct HealthCache {
    checked: Instant,
    quarantine: usize,
    stale: Vec<(String, Option<u64>)>,
}

impl Sort {
    const ALL: [Self; 3] = [Self::Newest, Self::Oldest, Self::Longest];

    fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest first",
            Self::Oldest => "Oldest first",
            Self::Longest => "Longest",
        }
    }
}

const CATEGORY_STOP_WORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "into", "about", "over", "under", "this", "that", "these",
    "those", "your", "you", "our", "their", "its", "his", "her", "are", "was", "were", "been",
    "being", "have", "has", "had", "will", "would", "can", "could", "should", "just", "premium",
    "episode", "episodes", "patreon", "week", "late", "today", "coming", "gonna", "video",
    "videos", "image", "images", "text", "post", "posts", "new", "part", "full", "archive",
    "update", "updates", "official", "trailer", "clip", "teaser", "final", "first", "last", "next",
    "more", "most", "some", "such", "only", "own", "same", "than", "too", "very", "dont", "doesnt",
    "didnt", "isnt", "arent", "wasnt", "werent", "wont", "cant",
];

fn normalize_category_text(title: &str, drop_brackets: bool) -> String {
    let mut output = String::with_capacity(title.len());
    let mut bracket_depth = 0usize;
    for character in title.chars() {
        if drop_brackets {
            if character == '[' {
                bracket_depth += 1;
                output.push(' ');
                continue;
            }
            if character == ']' {
                bracket_depth = bracket_depth.saturating_sub(1);
                output.push(' ');
                continue;
            }
            if bracket_depth > 0 {
                continue;
            }
        }
        let lower = character.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '-' {
            output.push(lower);
        } else {
            output.push(' ');
        }
    }
    output.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn category_token_ok(token: &str) -> bool {
    token.len() >= 3
        && !token.chars().all(|character| character.is_ascii_digit())
        && !CATEGORY_STOP_WORDS.contains(&token)
}

fn title_case_phrase(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .map(|word| {
            let mut capitalize = true;
            let mut result = String::with_capacity(word.len());
            for character in word.chars() {
                if character.is_alphabetic() {
                    if capitalize {
                        result.extend(character.to_uppercase());
                        capitalize = false;
                    } else {
                        result.extend(character.to_lowercase());
                    }
                } else {
                    if character == '-' {
                        capitalize = true;
                    } else {
                        capitalize = false;
                    }
                    result.push(character);
                }
            }
            result
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn discover_categories(posts: &[&Post]) -> Vec<Category> {
    let threshold = 5;
    let mut bigrams: HashMap<String, usize> = HashMap::new();
    let mut brackets: HashMap<String, usize> = HashMap::new();

    for post in posts {
        for part in post.title.split('[').skip(1) {
            if let Some((tag, _)) = part.split_once(']') {
                let normalized = normalize_category_text(tag, false);
                let word_count = normalized.split_whitespace().count();
                if word_count >= 2 && normalized.split_whitespace().any(category_token_ok) {
                    *brackets.entry(normalized).or_default() += 1;
                }
            }
        }

        let normalized = normalize_category_text(&post.title, true);
        let tokens = normalized
            .split_whitespace()
            .filter(|token| category_token_ok(token))
            .collect::<Vec<_>>();
        for pair in tokens.windows(2) {
            *bigrams
                .entry(format!("{} {}", pair[0], pair[1]))
                .or_default() += 1;
        }
    }

    let mut candidates: Vec<(usize, String, String)> = Vec::new();
    for (needle, count) in brackets {
        if count >= threshold {
            candidates.push((count + 1, title_case_phrase(&needle), needle));
        }
    }
    for (needle, count) in bigrams {
        if count >= threshold {
            candidates.push((count, title_case_phrase(&needle), needle));
        }
    }

    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.2.len().cmp(&a.2.len()))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut selected: Vec<Category> = Vec::new();
    for (_, label, needle) in candidates {
        if selected.len() >= 6 {
            break;
        }
        if selected
            .iter()
            .any(|category| category.needle.contains(&needle) || needle.contains(&category.needle))
        {
            continue;
        }
        selected.push(Category { label, needle });
    }
    selected
}

struct InstallTask {
    tool: downloader::Tool,
    receiver: Receiver<downloader::InstallEvent>,
    started: Instant,
    progress: f32,
    message: String,
}

struct RunTask {
    receiver: Receiver<downloader::RunEvent>,
    convert: bool,
    started: SystemTime,
    eta_started: Instant,
    progress: f32,
    message: String,
    ledger_id: String,
    url: String,
}

struct ConvertTask {
    receiver: Receiver<downloader::ConvertEvent>,
    progress: f32,
    message: String,
    started: Instant,
    since_epoch: u64,
    channel_id: Option<String>,
    channel_name: Option<String>,
    ledger_id: String,
    url: String,
}

struct MigrationTask {
    receiver: Receiver<downloader::ConvertEvent>,
    progress: f32,
    message: String,
    started: Instant,
}

struct UpdateTask {
    channel_id: String,
    channel_name: String,
    receiver: Receiver<downloader::UpdateEvent>,
    message: String,
    ledger_id: String,
    url: String,
    since_epoch: u64,
    convert: bool,
}

struct WatchViewData {
    post: Post,
    channel: Option<Channel>,
    up_next: Vec<Post>,
    provenance: Option<manifest::PostRecord>,
}

struct SeshatApp {
    catalog: Catalog,
    catalog_loading: bool,
    catalog_load: Option<Receiver<Result<Catalog, String>>>,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    view: View,
    filter: Filter,
    sort: Sort,
    search: String,
    search_tokens: Vec<String>,
    category_cache: HashMap<Option<String>, Vec<Category>>,
    filter_cache: Option<PostFilterCache>,
    dark: bool,
    accent_name: String,
    player: Option<PlayerKind>,
    player_pref: String,
    player_volume: f64,
    player_muted: bool,
    player_captions: bool,
    player_caption_delay: f64,
    caption_timing_open: bool,
    resume_playback: bool,
    archive_format: downloader::ArchiveFormat,
    embedded: Option<video::MpvPlayer>,
    video_fullscreen: bool,
    video_theater: bool,
    video_controls_opacity: f32,
    video_activity: Instant,
    video_seek_preview: Option<f64>,
    video_cursor_hidden: bool,
    display_required: bool,
    notice: Option<(String, Instant)>,
    error: Option<String>,
    settings_open: bool,
    settings_tab: SettingsTab,
    download_open: bool,
    download_scroll_reset: bool,
    downloader_exe: Option<PathBuf>,
    ffmpeg_exe: Option<PathBuf>,
    download_url: String,
    download_convert: bool,
    patreon_signed_in: bool,
    patreon_status_checked: Instant,
    patreon_login_check: Option<Receiver<Result<bool, String>>>,
    update_check: Option<Receiver<Result<Option<update::ReleaseInfo>, String>>>,
    update_checking: bool,
    update_manual: bool,
    update_release: Option<update::ReleaseInfo>,
    update_download: Option<Receiver<update::DownloadEvent>>,
    update_progress: f32,
    update_message: String,
    update_ready: Option<PathBuf>,
    update_error: Option<String>,
    update_dismissed: bool,
    tour_active: bool,
    tour_step: usize,
    tour_completed: bool,
    install_task: Option<InstallTask>,
    run_task: Option<RunTask>,
    convert_task: Option<ConvertTask>,
    migration_task: Option<MigrationTask>,
    update_task: Option<UpdateTask>,
    update_queue: VecDeque<String>,
    startup_updates_started: bool,
    channel_settings: Option<String>,
    archival_channels: HashSet<String>,
    auto_update_channels: HashSet<String>,
    delete_channel: Option<String>,
    watch_state: WatchState,
    watch_view_cache: Option<Arc<WatchViewData>>,
    last_progress_save: Instant,
    ledger: ledger::DownloadLedger,
    manifests: manifest::ManifestStore,
    verify_task: Option<Receiver<manifest::VerifyEvent>>,
    verify_progress: Option<(usize, usize, String)>,
    verify_mode: VerifyMode,
    last_verify: Option<manifest::VerifyReport>,
    reason_edit: Option<(String, String, String)>,
    health_cache: Option<HealthCache>,
    pending_transform: Option<(String, u64)>,
    last_scan: SystemTime,
    cache_size: u64,
    cache_size_check: Option<Receiver<u64>>,
    cache_size_checked: Instant,
    logo_star: egui::TextureHandle,
    logo_full: egui::TextureHandle,
    github_mark: egui::TextureHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VerifyMode {
    Files,
    Sources,
}

impl VerifyMode {
    fn label(self) -> &'static str {
        match self {
            Self::Files => "File verification",
            Self::Sources => "Deep verification from raw Patreon JSON",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsTab {
    Library,
    Appearance,
    Playback,
    Cache,
    Health,
    About,
}

impl SettingsTab {
    const ALL: [Self; 6] = [
        Self::Library,
        Self::Appearance,
        Self::Playback,
        Self::Cache,
        Self::Health,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Appearance => "Appearance",
            Self::Playback => "Playback",
            Self::Cache => "Cache",
            Self::Health => "Health",
            Self::About => "About",
        }
    }
}

#[derive(Clone, Copy)]
enum TourTarget {
    Home,
    Channels,
    Download,
    Settings(SettingsTab),
    Finish,
}

struct TourStep {
    title: &'static str,
    body: &'static str,
    target: TourTarget,
}

const TOUR_STEPS: [TourStep; 7] = [
    TourStep {
        title: "Welcome to Seshat",
        body: "Seshat keeps your Patreon library in one calm, private place. Browse creators, read posts, look through images, and watch videos without digging through folders. Everything stays on your computer, and this short tour shows you the basics.",
        target: TourTarget::Home,
    },
    TourStep {
        title: "Your creators",
        body: "A channel is a Patreon creator. Open a channel to see all of its saved posts, videos, and images in one place. Everything you see here is stored on your computer.",
        target: TourTarget::Channels,
    },
    TourStep {
        title: "Add Patreon posts",
        body: "Click the + button whenever you want more. Copy a link to a Patreon post or creator page, paste it into the download window, and Seshat will save that content to your library. You can refresh later to pick up new posts.",
        target: TourTarget::Download,
    },
    TourStep {
        title: "First-time setup",
        body: "On your first download, open Setup & tools. Seshat can install the downloader and video converter for you. Sign in to Patreon once, and future downloads can use that saved login.",
        target: TourTarget::Download,
    },
    TourStep {
        title: "Make it yours",
        body: "Settings lets you choose your library folder, switch between light and dark mode, and pick an accent color. You can also decide how videos should play. Your choices are saved automatically.",
        target: TourTarget::Settings(SettingsTab::Appearance),
    },
    TourStep {
        title: "Watch videos your way",
        body: "Videos can play right inside Seshat, with controls for play, skipping, volume, captions, theater mode, and fullscreen. If you prefer another player, choose it in Settings > Playback.",
        target: TourTarget::Settings(SettingsTab::Playback),
    },
    TourStep {
        title: "Find anything",
        body: "Search by title or description, filter by videos, images, or text, and use the category buttons to narrow things down. Sort by newest, oldest, or longest. That's it - your library is ready to enjoy. Replay this tour anytime in Settings > About.",
        target: TourTarget::Finish,
    },
];

impl SeshatApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let saved = load_settings();
        let tour_completed = saved.tour_completed.unwrap_or(false);
        let data_dir = std::env::var_os("PATREON_DIR")
            .map(PathBuf::from)
            .or(saved.data_dir)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DATA_DIR));
        let dark = saved.theme.as_deref() != Some("light");
        let accent_name = saved.accent.unwrap_or_else(|| "white".to_owned());
        let player_pref = saved.player.unwrap_or_else(|| "embedded".to_owned());
        Self::apply_theme(&cc.egui_ctx, dark, accent_color(&accent_name));

        let cache_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("cache");
        let player = player::find_player_for(&player_pref);

        let update_check = if bench_enabled() {
            None
        } else {
            Some(update::start_check())
        };
        let update_checking = update_check.is_some();
        let catalog_load = Some(start_catalog_load(data_dir.clone(), cache_dir.clone()));
        let logo_star = load_logo_texture(
            &cc.egui_ctx,
            include_bytes!("../assets/logo_star.png"),
            "seshat-logo-star",
        );
        let logo_full = load_logo_texture(
            &cc.egui_ctx,
            include_bytes!("../assets/logo_full.png"),
            "seshat-logo-full",
        );
        let github_mark = load_logo_texture(
            &cc.egui_ctx,
            include_bytes!("../assets/github-mark-white.png"),
            "seshat-github-mark",
        );

        Self {
            catalog: Catalog::default(),
            catalog_loading: true,
            catalog_load,
            data_dir,
            cache_dir,
            view: View::Home,
            filter: Filter::All,
            sort: Sort::Newest,
            search: String::new(),
            search_tokens: Vec::new(),
            category_cache: HashMap::new(),
            filter_cache: None,
            dark,
            accent_name,
            player,
            player_pref,
            player_volume: 100.0,
            player_muted: false,
            player_captions: true,
            player_caption_delay: 0.0,
            caption_timing_open: false,
            resume_playback: saved.resume_playback.unwrap_or(true),
            archive_format: saved
                .archive_format
                .as_deref()
                .and_then(downloader::ArchiveFormat::from_key)
                .unwrap_or(downloader::ArchiveFormat::H264),
            embedded: None,
            video_fullscreen: false,
            video_theater: false,
            video_controls_opacity: 0.0,
            video_activity: Instant::now(),
            video_seek_preview: None,
            video_cursor_hidden: false,
            display_required: false,
            notice: None,
            error: None,
            settings_open: false,
            settings_tab: SettingsTab::Library,
            download_open: false,
            download_scroll_reset: false,
            downloader_exe: downloader::find_downloader(),
            ffmpeg_exe: downloader::find_ffmpeg(),
            download_url: String::new(),
            download_convert: true,
            patreon_signed_in: false,
            patreon_status_checked: Instant::now(),
            patreon_login_check: Some(browser::start_saved_login_check()),
            update_check,
            update_checking,
            update_manual: false,
            update_release: None,
            update_download: None,
            update_progress: 0.0,
            update_message: String::new(),
            update_ready: None,
            update_error: None,
            update_dismissed: false,
            tour_active: !tour_completed,
            tour_step: 0,
            tour_completed,
            install_task: None,
            run_task: None,
            convert_task: None,
            migration_task: None,
            update_task: None,
            update_queue: VecDeque::new(),
            startup_updates_started: false,
            channel_settings: None,
            archival_channels: saved.archival.into_iter().collect(),
            auto_update_channels: saved.auto_update.into_iter().collect(),
            delete_channel: None,
            watch_state: WatchState::load(),
            watch_view_cache: None,
            last_progress_save: Instant::now(),
            ledger: ledger::DownloadLedger::load(),
            manifests: manifest::ManifestStore::new(),
            verify_task: None,
            verify_progress: None,
            verify_mode: VerifyMode::Files,
            last_verify: manifest::load_last_report(),
            reason_edit: None,
            health_cache: None,
            pending_transform: None,
            last_scan: SystemTime::now(),
            cache_size: 0,
            cache_size_check: None,
            cache_size_checked: Instant::now()
                .checked_sub(Duration::from_secs(60))
                .unwrap_or_else(Instant::now),
            logo_star,
            logo_full,
            github_mark,
        }
    }

    fn apply_theme(ctx: &egui::Context, dark: bool, accent: Color32) {
        let theme = if dark { Theme::Dark } else { Theme::Light };
        let mut style = (*ctx.style_of(theme)).clone();
        style.spacing.item_spacing = Vec2::new(9.0, 7.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style
            .text_styles
            .insert(egui::TextStyle::Heading, FontId::proportional(28.0));
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, FontId::proportional(11.5));

        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        if dark {
            visuals.panel_fill = DARK_BG;
            visuals.window_fill = Color32::from_rgb(18, 18, 18);
            visuals.extreme_bg_color = Color32::from_rgb(28, 28, 28);
            visuals.faint_bg_color = Color32::from_rgb(22, 22, 22);
            visuals.override_text_color = Some(Color32::from_rgb(241, 241, 241));
            visuals.widgets.noninteractive.bg_fill = DARK_BG;
            visuals.widgets.inactive.bg_fill = DARK_SURFACE;
            visuals.widgets.hovered.bg_fill = DARK_SURFACE_2;
            visuals.widgets.active.bg_fill = Color32::from_rgb(70, 70, 70);
        } else {
            visuals.panel_fill = Color32::WHITE;
            visuals.window_fill = Color32::from_rgb(249, 249, 249);
            visuals.extreme_bg_color = Color32::from_rgb(242, 242, 242);
            visuals.faint_bg_color = Color32::from_rgb(249, 249, 249);
            visuals.override_text_color = Some(Color32::from_rgb(15, 15, 15));
            visuals.widgets.noninteractive.bg_fill = Color32::WHITE;
            visuals.widgets.inactive.bg_fill = Color32::from_rgb(242, 242, 242);
            visuals.widgets.hovered.bg_fill = Color32::from_rgb(233, 233, 233);
            visuals.widgets.active.bg_fill = Color32::from_rgb(205, 205, 205);
        }
        visuals.selection.bg_fill = accent;
        let accent_luma = (accent.r() as u32 + accent.g() as u32 + accent.b() as u32) / 3;
        visuals.selection.stroke = Stroke::new(
            1.0,
            if accent_luma > 155 {
                Color32::from_rgb(18, 18, 18)
            } else {
                Color32::WHITE
            },
        );
        visuals.hyperlink_color = accent;
        visuals.widgets.inactive.corner_radius = 8.0.into();
        visuals.widgets.hovered.corner_radius = 8.0.into();
        visuals.widgets.active.corner_radius = 8.0.into();
        style.visuals = visuals;
        ctx.set_style_of(theme, style);
        ctx.set_theme(theme);
    }

    fn draw_logo_star(&self, ui: &Ui, rect: Rect) {
        paint_texture_fit(ui, rect, &self.logo_star);
    }

    fn draw_logo_full(&self, ui: &Ui, rect: Rect) {
        paint_texture_fit(ui, rect, &self.logo_full);
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.notice = Some((message.into(), Instant::now()));
    }

    fn diagnostics_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Seshat Archive {}\n", env!("CARGO_PKG_VERSION")));
        out.push_str(&format!("Archive folder: {}\n", self.data_dir.display()));
        out.push_str(&format!("Cache folder: {}\n", self.cache_dir.display()));
        out.push_str(&format!(
            "PatreonDownloader: {}\n",
            self.downloader_exe
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "not found".to_owned())
        ));
        out.push_str(&format!(
            "FFmpeg: {}\n",
            self.ffmpeg_exe
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "not found".to_owned())
        ));
        out.push_str(&format!(
            "Library: {} channels, {} posts, {} videos\n",
            self.catalog.channels.len(),
            self.catalog.posts.len(),
            self.catalog.videos().count()
        ));
        let scan_time = self
            .last_scan
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| format_unix(duration.as_secs()))
            .unwrap_or_else(|_| "unknown".to_owned());
        out.push_str(&format!("Last catalog scan: {scan_time}\n"));
        match &self.last_verify {
            Some(report) => out.push_str(&format!(
                "Last verification: {} | {} | {} files checked\n",
                format_unix(report.finished_at),
                report.summary(),
                report.checked
            )),
            None => out.push_str("Last verification: never\n"),
        }
        out.push_str(&format!(
            "Download ledger: {} entries, {} needing attention, last seq {}\n",
            self.ledger.entry_count(),
            self.ledger.failure_count(),
            self.ledger.last_seq()
        ));
        for entry in self.ledger.attention().iter().take(20) {
            out.push_str(&format!(
                "  {} | {} | seq {} | {} attempts | {} | {}\n",
                format_unix(entry.at),
                entry.status.label(),
                entry.seq,
                self.ledger.attempts_for_url(&entry.url),
                entry.url,
                entry.message
            ));
        }
        out.push_str("Recent ledger activity:\n");
        for entry in self.ledger.recent(10) {
            out.push_str(&format!(
                "  {} | seq {} | {} | {} | {}\n",
                format_unix(entry.at),
                entry.seq,
                entry.status.label(),
                entry.url,
                entry.message
            ));
        }
        out.push_str("State journal: library-state.jsonl (self_attested)\n");
        out.push_str("Custody manifests: self_attested\n");
        out.push_str(&format!(
            "Quarantined files: {}\n",
            count_quarantine_files(&self.data_dir)
        ));
        out.push_str("No cookies, tokens, or API keys are included.\n");
        out
    }

    fn persist_settings(&mut self) {
        if let Err(error) = save_settings(
            &self.data_dir,
            self.dark,
            &self.accent_name,
            &self.player_pref,
            &self.archival_channels,
            &self.auto_update_channels,
            self.resume_playback,
            self.archive_format,
            self.tour_completed,
        ) {
            self.notify(error);
        }
    }

    fn reload(&mut self, announce: bool) {
        match catalog::load_catalog(&self.data_dir, &self.cache_dir) {
            Ok(catalog) => {
                let channels = catalog.channels.len();
                let posts = catalog.posts.len();
                self.catalog = catalog;
                self.category_cache.clear();
                self.filter_cache = None;
                self.health_cache = None;
                self.watch_view_cache = None;
                self.error = None;
                self.last_scan = SystemTime::now();
                self.manifests.sync_catalog(&self.catalog);
                if let Some((channel_id, since)) = self.pending_transform.take() {
                    self.manifests.note_conversion(
                        &self.catalog,
                        &channel_id,
                        since,
                        manifest::TRANSFORM_COMMAND,
                    );
                }
                if announce {
                    self.notify(format!(
                        "Rescanned: {channels} {} · {posts} posts",
                        if channels == 1 { "channel" } else { "channels" }
                    ));
                }
            }
            Err(error) => {
                self.error = Some(error.clone());
                self.notify(error);
            }
        }
    }

    fn set_view(&mut self, view: View) {
        let keep_video = self
            .embedded
            .as_ref()
            .map(|player| matches!(&view, View::Watch(id) if id == player.post_id()))
            .unwrap_or(false);
        if !keep_video {
            self.stop_video();
        }
        if let View::Watch(id) = &view {
            self.record_view(id);
        }
        self.view = view;
    }

    fn view_key(&self) -> String {
        match &self.view {
            View::Home => "home".to_owned(),
            View::Channels => "channels".to_owned(),
            View::Bookmarks => "bookmarks".to_owned(),
            View::History => "history".to_owned(),
            View::Channel(id) => format!("channel:{id}"),
            View::Watch(id) => format!("watch:{id}"),
        }
    }

    fn active_channel_id(&self) -> Option<String> {
        match &self.view {
            View::Channel(id) => Some(id.clone()),
            View::Watch(id) => self.catalog.post(id).map(|post| post.channel_id.clone()),
            _ => None,
        }
    }

    fn categories_for(&mut self, channel_id: Option<&str>) -> Vec<Category> {
        let key = channel_id.map(str::to_owned);
        if let Some(categories) = self.category_cache.get(&key) {
            return categories.clone();
        }
        let posts = self
            .catalog
            .posts
            .iter()
            .filter(|post| channel_id.is_none_or(|id| post.channel_id == id))
            .collect::<Vec<_>>();
        let categories = discover_categories(&posts);
        self.category_cache.insert(key, categories.clone());
        categories
    }

    fn matches_search(&self, post: &Post) -> bool {
        self.search_tokens
            .iter()
            .all(|token| post.search_text.contains(token))
    }

    fn filtered_posts(&self, channel_id: Option<&str>) -> Vec<&Post> {
        let Some(cache) = self.filter_cache.as_ref() else {
            return Vec::new();
        };
        if cache.channel.as_deref() != channel_id
            || cache.filter != self.filter
            || cache.sort != self.sort
            || cache.search != self.search
        {
            return Vec::new();
        }
        cache
            .indices
            .iter()
            .filter_map(|index| self.catalog.posts.get(*index))
            .collect()
    }

    fn filtered_count(&self, channel_id: Option<&str>) -> usize {
        let Some(cache) = self.filter_cache.as_ref() else {
            return 0;
        };
        if cache.channel.as_deref() != channel_id
            || cache.filter != self.filter
            || cache.sort != self.sort
            || cache.search != self.search
        {
            return 0;
        }
        cache.indices.len()
    }

    fn ensure_filter_cache(&mut self, channel_id: Option<&str>) {
        let fresh = self.filter_cache.as_ref().is_some_and(|cache| {
            cache.channel.as_deref() == channel_id
                && cache.filter == self.filter
                && cache.sort == self.sort
                && cache.search == self.search
        });
        if fresh {
            return;
        }

        let mut indices = self
            .catalog
            .posts
            .iter()
            .enumerate()
            .filter(|(_, post)| channel_id.is_none_or(|id| post.channel_id == id))
            .filter(|(_, post)| self.filter.matches(post))
            .filter(|(_, post)| {
                self.search_tokens
                    .iter()
                    .all(|token| post.search_text.contains(token))
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();

        match self.sort {
            Sort::Newest => {}
            Sort::Oldest => indices.reverse(),
            Sort::Longest => {
                let posts = &self.catalog.posts;
                indices.sort_by(|a, b| {
                    let a = &posts[*a];
                    let b = &posts[*b];
                    b.duration
                        .partial_cmp(&a.duration)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| b.published_at.cmp(&a.published_at))
                });
            }
        }

        self.filter_cache = Some(PostFilterCache {
            channel: channel_id.map(str::to_owned),
            filter: self.filter.clone(),
            sort: self.sort,
            search: self.search.clone(),
            indices,
        });
    }

    fn prefers_embedded(&self) -> bool {
        matches!(self.player_pref.as_str(), "embedded" | "auto")
    }

    fn set_display_required(&mut self, required: bool) {
        if self.display_required != required {
            self.display_required = required;
            power::set_display_required(required);
        }
    }

    fn refresh_display_required(&mut self) {
        let playing = self.embedded.as_ref().is_some_and(|player| {
            let state = player.state();
            !state.paused && !player.is_finished()
        });
        self.set_display_required(playing);
    }

    fn stop_video(&mut self) {
        self.save_current_progress();
        self.embedded = None;
        self.video_theater = false;
        self.caption_timing_open = false;
        self.video_controls_opacity = 0.0;
        self.video_seek_preview = None;
        self.set_display_required(false);
    }

    fn record_view(&mut self, post_id: &str) {
        if self
            .catalog
            .post(post_id)
            .is_some_and(|post| post.has_video())
        {
            self.watch_state.record_view(post_id);
            self.watch_state.save();
        }
    }

    fn toggle_bookmark(&mut self, post_id: &str) {
        if !self
            .catalog
            .post(post_id)
            .is_some_and(|post| post.has_video())
        {
            return;
        }
        let active = self.watch_state.toggle_bookmark(post_id);
        self.watch_state.save();
        self.notify(if active {
            "Saved for later."
        } else {
            "Removed from saved videos."
        });
    }

    fn save_current_progress(&mut self) {
        let Some((post_id, state)) = self
            .embedded
            .as_ref()
            .map(|player| (player.post_id().to_owned(), player.state()))
        else {
            return;
        };
        if state.duration > 0.0 {
            self.watch_state
                .update_progress(&post_id, state.time, state.duration);
            self.watch_state.save();
        }
    }

    fn tick_watch_progress(&mut self) {
        if self.last_progress_save.elapsed() < Duration::from_secs(5) {
            return;
        }
        self.last_progress_save = Instant::now();
        self.save_current_progress();
    }

    fn play_post(&mut self, post_id: &str) {
        let Some(post) = self.catalog.post(post_id).cloned() else {
            return;
        };
        let resume_at = if self.resume_playback {
            self.watch_state.resume_position(&post.id)
        } else {
            None
        };
        if self.prefers_embedded() {
            if let Some(video_path) = post.video_path.as_ref() {
                if !video::library_available() {
                    self.notify("In-app playback needs libmpv-2.dll. Opening the external player.");
                } else {
                    match video::MpvPlayer::open(
                        &post.id,
                        video_path,
                        self.player_volume,
                        self.player_muted,
                        self.player_captions,
                        resume_at,
                    ) {
                        Ok(player) => {
                            player.set_caption_delay(self.player_caption_delay);
                            self.stop_video();
                            self.embedded = Some(player);
                            self.video_controls_opacity = 1.0;
                            self.video_activity = Instant::now();
                            if let Some(start) = resume_at {
                                self.notify(format!("Resuming at {}.", format_time(start)));
                            } else {
                                self.notify("Playing in Seshat.");
                            }
                            return;
                        }
                        Err(error) => {
                            self.notify(format!(
                                "In-app playback unavailable ({error}). Opening the external player."
                            ));
                        }
                    }
                }
            }
        }
        let Some(player) = self.player.clone() else {
            self.notify("No video player found. Install mpv, ffplay, or VLC.");
            return;
        };
        let watch_dir = self.cache_dir.join("watch-later");
        match player::play(&post, &player, &watch_dir) {
            Ok(()) => self.notify(format!("Opening {}...", player.name())),
            Err(error) => self.notify(error),
        }
    }

    fn start_tour(&mut self) {
        self.stop_video();
        self.video_fullscreen = false;
        self.tour_active = true;
        self.tour_step = 0;
        self.apply_tour_step();
    }

    fn apply_tour_step(&mut self) {
        let step = &TOUR_STEPS[self.tour_step.min(TOUR_STEPS.len() - 1)];
        match step.target {
            TourTarget::Home | TourTarget::Finish => {
                self.settings_open = false;
                self.download_open = false;
                self.view = View::Home;
            }
            TourTarget::Channels => {
                self.settings_open = false;
                self.download_open = false;
                self.view = View::Channels;
            }
            TourTarget::Download => {
                self.settings_open = false;
                self.download_open = true;
                self.download_scroll_reset = true;
            }
            TourTarget::Settings(tab) => {
                self.download_open = false;
                self.settings_open = true;
                self.settings_tab = tab;
            }
        }
    }

    fn finish_tour(&mut self, completed: bool) {
        self.tour_active = false;
        self.tour_step = 0;
        self.settings_open = false;
        self.download_open = false;
        self.view = View::Home;
        self.tour_completed = true;
        self.persist_settings();
        self.notify(if completed {
            "Guided tour finished - replay it any time in Settings > About."
        } else {
            "Tour skipped - replay it any time in Settings > About."
        });
    }

    fn tour_modal(&mut self, ctx: &egui::Context) {
        if !self.tour_active {
            return;
        }
        let step_index = self.tour_step.min(TOUR_STEPS.len() - 1);
        let step = &TOUR_STEPS[step_index];
        let last_step = step_index + 1 >= TOUR_STEPS.len();
        let empty_archive = self.catalog.channels.is_empty();
        let body = match (step_index, empty_archive) {
            (0, true) => {
                "Seshat keeps your Patreon library in one private place. This short tour shows how to add your first creator, download posts, and make Seshat your own."
            }
            (1, true) => {
                "Channels you add will appear here. Each channel is a Patreon creator, and opening one shows all of their saved posts."
            }
            (6, true) => {
                "Once you download your first channel, search, category buttons, and sorting will make it easy to find a post. Replay this tour anytime in Settings > About."
            }
            _ => step.body,
        };

        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let mut next = false;
        let mut back = false;
        let mut skip = false;
        let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));

        let backdrop_rect = ctx.viewport_rect();
        egui::Area::new(egui::Id::unique("seshat-tour-backdrop"))
            .order(egui::Order::Tooltip)
            .fixed_pos(backdrop_rect.min)
            .show(ctx, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(backdrop_rect.size(), Sense::click_and_drag());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(150));
            });

        egui::Area::new(egui::Id::unique("seshat-tour-card"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(18.0)
                    .inner_margin(Margin::symmetric(28, 24))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    ))
                    .show(ui, |ui| {
                        ui.set_width(540.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(
                                RichText::new("GUIDED TOUR")
                                    .size(10.0)
                                    .strong()
                                    .color(visuals.weak_text_color()),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(egui::Label::new(
                                    RichText::new(format!(
                                        "{} / {}",
                                        step_index + 1,
                                        TOUR_STEPS.len()
                                    ))
                                    .size(10.5)
                                    .color(visuals.weak_text_color()),
                                ));
                            });
                        });
                        ui.add_space(8.0);
                        let (progress, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 3.0),
                            Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(progress, 1.5, visuals.widgets.inactive.bg_fill);
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                progress.min,
                                Vec2::new(
                                    progress.width()
                                        * ((step_index + 1) as f32 / TOUR_STEPS.len() as f32),
                                    progress.height(),
                                ),
                            ),
                            1.5,
                            accent_color(&self.accent_name),
                        );
                        ui.add_space(16.0);
                        ui.add(egui::Label::new(
                            RichText::new(step.title).size(24.0).strong(),
                        ));
                        ui.add_space(9.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(body)
                                    .size(13.5)
                                    .color(visuals.weak_text_color()),
                            )
                            .wrap(),
                        );
                        ui.add_space(20.0);
                        ui.horizontal(|ui| {
                            if !last_step && ui.link("Skip tour").clicked() {
                                skip = true;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let label = if last_step { "Finish" } else { "Next" };
                                let (fill, text_color) = if visuals.dark_mode {
                                    (Color32::WHITE, Color32::BLACK)
                                } else {
                                    (Color32::from_rgb(24, 24, 24), Color32::WHITE)
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label).strong().color(text_color),
                                        )
                                        .fill(fill)
                                        .corner_radius(8.0)
                                        .min_size(Vec2::new(96.0, 34.0)),
                                    )
                                    .clicked()
                                {
                                    next = true;
                                }
                                if step_index > 0
                                    && ui
                                        .add(
                                            egui::Button::new("Back")
                                                .min_size(Vec2::new(72.0, 34.0)),
                                        )
                                        .clicked()
                                {
                                    back = true;
                                }
                            });
                        });
                    });
            });

        if skip || escape {
            self.finish_tour(false);
        } else if next {
            if last_step {
                self.finish_tour(true);
            } else {
                self.tour_step += 1;
                self.apply_tour_step();
                ctx.request_repaint();
            }
        } else if back {
            self.tour_step = self.tour_step.saturating_sub(1);
            self.apply_tour_step();
            ctx.request_repaint();
        }
    }

    fn titlebar(&self, ui: &mut Ui) {
        let height = 34.0;
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);

        let maximized = ui
            .ctx()
            .input(|input| input.viewport().maximized.unwrap_or(false));
        let button_width = 46.0;
        let buttons_width = button_width * 3.0;
        let drag_rect = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.right() - buttons_width, rect.bottom()),
        );
        let drag = ui.interact(
            drag_rect,
            ui.scope_id().with("custom-titlebar-drag"),
            Sense::click_and_drag(),
        );
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        if drag.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if drag.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        let y = rect.top();
        let mut x = rect.right() - buttons_width;
        let minimize_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(button_width, height));
        if window_button(
            ui,
            minimize_rect,
            TitleButton::Minimize,
            "titlebar-minimize",
        )
        .clicked()
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        x += button_width;

        let maximize_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(button_width, height));
        if window_button(
            ui,
            maximize_rect,
            if maximized {
                TitleButton::Restore
            } else {
                TitleButton::Maximize
            },
            "titlebar-maximize",
        )
        .clicked()
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        x += button_width;

        let close_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(button_width, height));
        if window_button(ui, close_rect, TitleButton::Close, "titlebar-close").clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let available = ui.available_width();
        let max_width = 1660.0;
        let pad = ((available - max_width) / 2.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(available.min(max_width));
                self.header_inner(ui);
            });
        });
    }

    fn settings_modal(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }

        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let mut choose_folder = false;
        let mut use_default = false;
        let mut close = false;
        let mut clear_cache = false;
        let mut clear_resume = false;
        let mut open_cache = false;
        let mut replay_tour = false;
        let mut check_updates = false;
        let mut download_update = false;
        let mut start_install = false;
        let mut verify_archive = false;
        let mut deep_verify_archive = false;
        let mut start_migration = false;
        let mut retry_download: Option<(String, String)> = None;
        let mut dismiss_download: Option<String> = None;
        let mut copy_diagnostics = false;
        let mut export_diagnostics = false;

        egui::Modal::new(egui::Id::unique("seshat-settings-modal"))
            .backdrop_color(Color32::from_black_alpha(185))
            .frame(
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(16.0)
                    .inner_margin(Margin::symmetric(24, 20))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    )),
            )
            .show(ctx, |ui| {
                ui.set_width(760.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(
                        RichText::new("Settings").size(24.0).strong(),
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if modal_close_button(ui).on_hover_text("Close").clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(12.0);

                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(150.0, 440.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(150.0);
                            for tab in SettingsTab::ALL {
                                if nav_tab(ui, tab.label(), self.settings_tab == tab, None)
                                    .clicked()
                                {
                                    self.settings_tab = tab;
                                }
                                ui.add_space(2.0);
                            }
                        },
                    );
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(12.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(540.0, 440.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(540.0);
                            ui.set_min_height(440.0);
                            match self.settings_tab {
                                SettingsTab::Library => {
                                    settings_header(ui, SettingsTab::Library, &visuals);
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Seshat scans every immediate subfolder containing page_*.json as a channel.",
                                        )
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Archive folder").size(13.0).strong(),
                                    ));
                                    ui.add_space(5.0);
                                    settings_path_box(ui, &visuals, &self.data_dir.display().to_string());
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if ui.button("Choose folder").clicked() {
                                            choose_folder = true;
                                        }
                                        if ui.button("Use default").clicked() {
                                            use_default = true;
                                        }
                                        if ui.button("Rescan").clicked() {
                                            self.reload(true);
                                            self.enqueue_auto_updates(true);
                                        }
                                        if ui
                                            .button("Open folder")
                                            .on_hover_text("Open the archive folder in Explorer")
                                            .clicked()
                                        {
                                            open_in_explorer(&self.data_dir);
                                        }
                                    });
                                    ui.add_space(12.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "{} channels | {} posts",
                                            self.catalog.channels.len(),
                                            self.catalog.posts.len()
                                        ))
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ));
                                    ui.add_space(16.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Settings file: {}",
                                            settings_path().display()
                                        ))
                                        .size(10.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                }
                                SettingsTab::Appearance => {
                                    settings_header(ui, SettingsTab::Appearance, &visuals);
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Theme").size(13.0).strong(),
                                    ));
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if theme_button(ui, self.dark)
                                            .on_hover_text("Toggle theme")
                                            .clicked()
                                        {
                                            self.dark = !self.dark;
                                            Self::apply_theme(
                                                ctx,
                                                self.dark,
                                                accent_color(&self.accent_name),
                                            );
                                            self.persist_settings();
                                        }
                                        ui.add_space(7.0);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.add(egui::Label::new(
                                                RichText::new(if self.dark {
                                                    "Dark theme"
                                                } else {
                                                    "Light theme"
                                                })
                                                .size(13.0)
                                                .strong(),
                                            ));
                                            ui.add(egui::Label::new(
                                                RichText::new(
                                                    "Click the icon to switch appearance.",
                                                )
                                                .size(10.5)
                                                .color(visuals.weak_text_color()),
                                            ));
                                        });
                                    });

                                    ui.add_space(18.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Accent color").size(13.0).strong(),
                                    ));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{} · used for selections, links, and active highlights.",
                                                accent_label(&self.accent_name)
                                            ))
                                            .size(11.0)
                                            .color(visuals.weak_text_color()),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(8.0);
                                    let mut chosen_accent = None;
                                    ui.horizontal_wrapped(|ui| {
                                        for (key, label, rgb) in ACCENT_OPTIONS {
                                            let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                                            let selected = self.accent_name == *key;
                                            let (rect, response) = ui.allocate_exact_size(
                                                Vec2::splat(30.0),
                                                Sense::click(),
                                            );
                                            let painter = ui.painter();
                                            if response.hovered() {
                                                painter.circle_filled(
                                                    rect.center(),
                                                    15.0,
                                                    if self.dark {
                                                        Color32::from_white_alpha(18)
                                                    } else {
                                                        Color32::from_black_alpha(14)
                                                    },
                                                );
                                            }
                                            painter.circle_filled(rect.center(), 10.0, color);
                                            painter.circle_stroke(
                                                rect.center(),
                                                if selected { 13.0 } else { 12.0 },
                                                Stroke::new(
                                                    if selected { 1.6 } else { 1.0 },
                                                    if selected {
                                                        visuals.text_color()
                                                    } else {
                                                        visuals.weak_text_color()
                                                    },
                                                ),
                                            );
                                            if response.clicked() {
                                                chosen_accent = Some(*key);
                                            }
                                            response.on_hover_text(*label);
                                        }
                                    });
                                    if let Some(key) = chosen_accent {
                                        self.accent_name = key.to_owned();
                                        Self::apply_theme(
                                            ctx,
                                            self.dark,
                                            accent_color(&self.accent_name),
                                        );
                                        self.persist_settings();
                                    }

                                }
                                SettingsTab::Playback => {
                                    settings_header(ui, SettingsTab::Playback, &visuals);
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Archive format").size(13.0).strong(),
                                    ));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Choose how downloaded videos are stored. This affects new conversions and the batch conversion below; it does not rewrite files until you start the batch.",
                                            )
                                            .size(11.5)
                                            .color(visuals.weak_text_color()),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(8.0);
                                    let before_format = self.archive_format;
                                    ui.horizontal(|ui| {
                                        for format in [
                                            downloader::ArchiveFormat::Mkv,
                                            downloader::ArchiveFormat::H264,
                                            downloader::ArchiveFormat::H265,
                                        ] {
                                            ui.selectable_value(
                                                &mut self.archive_format,
                                                format,
                                                format.label(),
                                            );
                                        }
                                    });
                                    if self.archive_format != before_format {
                                        self.persist_settings();
                                    }
                                    ui.add_space(8.0);
                                    note_box(ui, &visuals, self.archive_format.description());
                                    ui.add_space(10.0);
                                    let has_videos = self
                                        .catalog
                                        .posts
                                        .iter()
                                        .any(|post| post.has_archived_video());
                                    let running = self.migration_task.is_some();
                                    let busy = self.run_task.is_some()
                                        || self.convert_task.is_some()
                                        || self.update_task.is_some()
                                        || self.install_task.is_some();
                                    if ui
                                        .add_enabled(
                                            has_videos && !running && !busy,
                                            egui::Button::new(if running {
                                                "Converting archived videos..."
                                            } else {
                                                "Convert all archived videos"
                                            }),
                                        )
                                        .clicked()
                                    {
                                        start_migration = true;
                                    }
                                    if let Some(task) = &self.migration_task {
                                        ui.add_space(8.0);
                                        let eta = format_eta(task.progress, task.started);
                                        thin_progress_bar(
                                            ui,
                                            task.progress,
                                            &task.message,
                                            eta.as_deref(),
                                        );
                                    }
                                    ui.add_space(14.0);
                                    ui.separator();
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Archived videos play inside Seshat by default using libmpv. Choose an external player if you prefer, or switch back to the in-app player.",
                                        )
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(12.0);
                                    ui.horizontal(|ui| {
                                        ui.add(egui::Label::new(
                                            RichText::new("Preferred player").size(13.0).strong(),
                                        ));
                                        let before = self.player_pref.clone();
                                        egui::ComboBox::from_id_salt("player-pref")
                                            .selected_text(player_preference_label(
                                                &self.player_pref,
                                            ))
                                            .show_ui(ui, |ui| {
                                                for (key, label) in [
                                                    ("embedded", "In-app player"),
                                                    ("auto", "Auto detect"),
                                                    ("mpv", "mpv"),
                                                    ("ffplay", "ffplay"),
                                                    ("vlc", "VLC"),
                                                ] {
                                                    ui.selectable_value(
                                                        &mut self.player_pref,
                                                        key.to_owned(),
                                                        label,
                                                    );
                                                }
                                            });
                                        if self.player_pref != before {
                                            self.player = player::find_player_for(
                                                &self.player_pref,
                                            );
                                            if !self.prefers_embedded() {
                                                self.stop_video();
                                            }
                                            self.persist_settings();
                                            if self.player.is_none() {
                                                self.notify(
                                                    "No matching player was found. Seshat will use the next available player.",
                                                );
                                            }
                                        }
                                    });
                                    ui.add_space(8.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Detected: {}",
                                            self.player
                                                .as_ref()
                                                .map(PlayerKind::name)
                                                .unwrap_or("none")
                                        ))
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ));
                                    ui.add_space(4.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(if video::library_available() {
                                            "In-app renderer ready (libmpv)".to_owned()
                                        } else {
                                            "In-app renderer unavailable - add libmpv-2.dll to %APPDATA%\\SeshatArchive\\tools\\libmpv".to_owned()
                                        })
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(14.0);
                                    if ui
                                        .checkbox(
                                            &mut self.resume_playback,
                                            "Resume in-app videos from the last position",
                                        )
                                        .changed()
                                    {
                                        self.persist_settings();
                                    }
                                    ui.add_space(14.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Resume history").size(13.0).strong(),
                                    ));
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "External mpv stores resume positions in the watch-later folder.",
                                        )
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(8.0);
                                    if ui.button("Clear resume history").clicked() {
                                        clear_resume = true;
                                    }
                                }
                                SettingsTab::Cache => {
                                    if self.cache_size_check.is_none()
                                        && self.cache_size_checked.elapsed()
                                            >= Duration::from_secs(30)
                                    {
                                        self.cache_size_checked = Instant::now();
                                        self.cache_size_check = Some(
                                            start_directory_size_check(self.cache_dir.clone()),
                                        );
                                    }
                                    settings_header(ui, SettingsTab::Cache, &visuals);
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Generated thumbnails, posters, display images, and mirrored remote artwork.",
                                        )
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Cache folder").size(13.0).strong(),
                                    ));
                                    ui.add_space(5.0);
                                    settings_path_box(ui, &visuals, &self.cache_dir.display().to_string());
                                    ui.add_space(8.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Size: {:.1} MB",
                                            self.cache_size as f64 / (1024.0 * 1024.0)
                                        ))
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ));
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if ui.button("Open cache folder").clicked() {
                                            open_cache = true;
                                        }
                                        if ui.button("Clear cached images").clicked() {
                                            clear_cache = true;
                                        }
                                    });
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Cleared images are regenerated the next time the archive is loaded.",
                                        )
                                        .size(11.0)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                }
                                SettingsTab::Health => {
                                    settings_header(ui, SettingsTab::Health, &visuals);
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Verify the archive, not just the tasks")
                                            .size(13.0)
                                            .strong(),
                                    ));
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Seshat re-reads every tracked file, compares size and SHA-256 against the custody manifest, and reports anything missing or changed.",
                                        )
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(10.0);
                                    if let Some((checked, total, path)) = &self.verify_progress {
                                        let fraction = if *total == 0 {
                                            0.0
                                        } else {
                                            *checked as f32 / *total as f32
                                        };
                                        thin_progress_bar(
                                            ui,
                                            fraction,
                                            &format!(
                                                "{}: {checked} of {total}",
                                                self.verify_mode.label()
                                            ),
                                            None,
                                        );
                                        if !path.is_empty() {
                                            ui.add(egui::Label::new(
                                                RichText::new(path)
                                                    .size(10.5)
                                                    .color(visuals.weak_text_color()),
                                            ).truncate());
                                        }
                                    } else {
                                        let can_verify = !self.catalog.posts.is_empty();
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add_enabled(
                                                    can_verify,
                                                    egui::Button::new("Verify files"),
                                                )
                                                .clicked()
                                            {
                                                verify_archive = true;
                                            }
                                            if ui
                                                .add_enabled(
                                                    self.data_dir.is_dir(),
                                                    egui::Button::new("Deep verify"),
                                                )
                                                .on_hover_text(
                                                    "Rebuild the expected video list from raw Patreon JSON and compare it with the archive, without trusting the catalog.",
                                                )
                                                .clicked()
                                            {
                                                deep_verify_archive = true;
                                            }
                                        });
                                    }
                                    if let Some(report) = &self.last_verify {
                                        ui.add_space(8.0);
                                        ui.add(egui::Label::new(
                                            RichText::new(format!(
                                                "Last check {} | {}",
                                                format_unix(report.finished_at),
                                                report.summary()
                                            ))
                                            .size(11.5)
                                            .color(visuals.weak_text_color()),
                                        ).wrap());
                                        for issue in report.issues.iter().take(4) {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{}: {} ({})",
                                                        issue.title, issue.problem, issue.kind
                                                    ))
                                                    .size(11.0)
                                                    .color(Color32::from_rgb(214, 170, 92)),
                                                )
                                                .wrap(),
                                            );
                                        }
                                        if report.has_issues() && report.issues.len() > 4 {
                                            ui.add(egui::Label::new(
                                                RichText::new(format!(
                                                    "...and {} more issues",
                                                    report.issues.len() - 4
                                                ))
                                                .size(11.0)
                                                .color(visuals.weak_text_color()),
                                            ));
                                        }
                                    }
                                    ui.add_space(14.0);
                                    ui.separator();
                                    ui.add_space(10.0);
                                    let failures = self.ledger.attention();
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Downloads needing attention ({})",
                                            failures.len()
                                        ))
                                        .size(13.0)
                                        .strong(),
                                    ));
                                    if failures.is_empty() {
                                        ui.add(egui::Label::new(
                                            RichText::new(
                                                "No failed downloads are waiting. The ledger still records every attempt.",
                                            )
                                            .size(11.5)
                                            .color(visuals.weak_text_color()),
                                        ).wrap());
                                    }
                                    for entry in failures.iter().take(3) {
                                        let attempts = self.ledger.attempts_for_url(&entry.url);
                                        Frame::NONE
                                            .fill(visuals.widgets.inactive.bg_fill)
                                            .corner_radius(9.0)
                                            .inner_margin(Margin::symmetric(11, 9))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    ui.add(egui::Label::new(
                                                        RichText::new(entry.status.label())
                                                            .size(11.0)
                                                            .strong()
                                                            .color(Color32::from_rgb(226, 112, 112)),
                                                    ));
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(truncate(&entry.url, 72))
                                                                .size(11.0)
                                                                .color(visuals.weak_text_color()),
                                                        )
                                                        .truncate(),
                                                    );
                                                });
                                                ui.add(egui::Label::new(
                                                    RichText::new(format!(
                                                        "{} | {} attempt{}",
                                                        &entry.message,
                                                        attempts,
                                                        if attempts == 1 { "" } else { "s" }
                                                    ))
                                                    .size(11.0)
                                                    .color(visuals.weak_text_color()),
                                                ).wrap());
                                                if let Some(cause) = &entry.caused_by {
                                                    ui.add(egui::Label::new(
                                                        RichText::new(format!(
                                                            "caused by {} ({})",
                                                            cause.row_id, cause.link_author
                                                        ))
                                                        .size(10.0)
                                                        .color(visuals.weak_text_color()),
                                                    ));
                                                }
                                                ui.add_space(5.0);
                                                ui.horizontal(|ui| {
                                                    if ui.button("Retry").clicked() {
                                                        retry_download = Some((
                                                            entry.url.clone(),
                                                            entry.id.clone(),
                                                        ));
                                                    }
                                                    if ui.button("Dismiss").clicked() {
                                                        dismiss_download =
                                                            Some(entry.url.clone());
                                                    }
                                                    ui.add(egui::Label::new(
                                                        RichText::new(format!(
                                                            "{} | {}",
                                                            format_unix(entry.at),
                                                            entry
                                                                .channel_name
                                                                .as_deref()
                                                                .unwrap_or("unknown channel")
                                                        ))
                                                        .size(10.0)
                                                        .color(visuals.weak_text_color()),
                                                    ));
                                                });
                                            });
                                        ui.add_space(6.0);
                                    }
                                    if failures.len() > 3 {
                                        ui.add(egui::Label::new(
                                            RichText::new(format!(
                                                "...and {} more failed attempts",
                                                failures.len() - 3
                                            ))
                                            .size(11.0)
                                            .color(visuals.weak_text_color()),
                                        ));
                                    }
                                    let stale = self
                                        .health_cache
                                        .as_ref()
                                        .map(|cache| cache.stale.as_slice())
                                        .unwrap_or(&[]);
                                    if !stale.is_empty() {
                                        ui.add_space(10.0);
                                        ui.add(egui::Label::new(
                                            RichText::new("Stale auto-update channels")
                                                .size(12.0)
                                                .strong(),
                                        ));
                                        for (name, last) in stale.iter().take(3) {
                                            ui.add(egui::Label::new(
                                                RichText::new(format!(
                                                    "{} | last success: {}",
                                                    name,
                                                    last.map(format_unix)
                                                        .unwrap_or_else(|| "never".to_owned())
                                                ))
                                                .size(11.0)
                                                .color(Color32::from_rgb(214, 170, 92)),
                                            ));
                                        }
                                        if stale.len() > 3 {
                                            ui.add(egui::Label::new(
                                                RichText::new(format!(
                                                    "...and {} more stale channels",
                                                    stale.len() - 3
                                                ))
                                                .size(10.5)
                                                .color(visuals.weak_text_color()),
                                            ));
                                        }
                                    }
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Diagnostics").size(13.0).strong(),
                                    ));
                                    let last_download = self
                                        .ledger
                                        .last_status(ledger::LedgerStatus::Downloaded)
                                        .map(|entry| format_unix(entry.at))
                                        .unwrap_or_else(|| "never".to_owned());
                                    let last_conversion = self
                                        .ledger
                                        .last_status(ledger::LedgerStatus::Converted)
                                        .map(|entry| format_unix(entry.at))
                                        .unwrap_or_else(|| "never".to_owned());
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Last download: {last_download} | last conversion: {last_conversion}"
                                        ))
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    let quarantine = self
                                        .health_cache
                                        .as_ref()
                                        .map(|cache| cache.quarantine)
                                        .unwrap_or(0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Quarantined files: {quarantine} | ledger entries: {}",
                                            self.ledger.entry_count()
                                        ))
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                    ));
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        if ui.button("Copy diagnostics").clicked() {
                                            copy_diagnostics = true;
                                        }
                                        if ui.button("Export diagnostics").clicked() {
                                            export_diagnostics = true;
                                        }
                                        if ui.button("Open archive folder").clicked() {
                                            open_in_explorer(&self.data_dir);
                                        }
                                    });
                                    ui.add_space(6.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "The bundle records paths, versions, recent failures, and verification results. It never includes cookies, tokens, or API keys.",
                                        )
                                        .size(10.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                }
                                SettingsTab::About => {
                                    settings_header(ui, SettingsTab::About, &visuals);
                                    ui.add_space(10.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Seshat Archive").size(18.0).strong(),
                                    ));
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Version {} | native Rust desktop app",
                                            env!("CARGO_PKG_VERSION")
                                        ))
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ));
                                    ui.add_space(14.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "{} channels | {} posts | {} videos",
                                            self.catalog.channels.len(),
                                            self.catalog.posts.len(),
                                            self.catalog.videos().count()
                                        ))
                                        .size(13.0),
                                    ));
                                    ui.add_space(8.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "Player: {}",
                                            self.player
                                                .as_ref()
                                                .map(PlayerKind::name)
                                                .unwrap_or("not found")
                                        ))
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ));
                                    ui.add_space(12.0);
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Named for Seshat, the Egyptian goddess of writing, records, and libraries.",
                                        )
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(12.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Support the project").size(13.0).strong(),
                                    ));
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "If Seshat has been useful, crypto tips are welcome. No account, no subscription.",
                                        )
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(6.0);
                                    if ui.link("zaps.bio/support/xSx1dS").clicked() {
                                        ctx.open_url(OpenUrl::new_tab(
                                            "https://zaps.bio/support/xSx1dS",
                                        ));
                                    }
                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.add(egui::Label::new(
                                            RichText::new("Updates").size(13.0).strong(),
                                        ));
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let can_check = !self.update_checking
                                                    && self.update_download.is_none()
                                                    && self.update_ready.is_none();
                                                if ui
                                                    .add_enabled(
                                                        can_check,
                                                        egui::Button::new(
                                                            if self.update_checking {
                                                                "Checking..."
                                                            } else {
                                                                "Check for updates"
                                                            },
                                                        ),
                                                    )
                                                    .clicked()
                                                {
                                                    check_updates = true;
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(4.0);
                                    if self.update_checking {
                                        ui.add(egui::Label::new(
                                            RichText::new("Checking GitHub for a new release...")
                                                .size(11.5)
                                                .color(visuals.weak_text_color()),
                                        ));
                                    } else if self.update_download.is_some() {
                                        thin_progress_bar(
                                            ui,
                                            self.update_progress,
                                            &self.update_message,
                                            None,
                                        );
                                    } else if self.update_ready.is_some() {
                                        ui.add(egui::Label::new(
                                            RichText::new("Update downloaded. Restart to finish.")
                                                .size(11.5)
                                                .color(visuals.weak_text_color()),
                                        ));
                                        ui.add_space(6.0);
                                        if update_primary_button(
                                            ui,
                                            "Restart and update",
                                            self.dark,
                                        )
                                        .clicked()
                                        {
                                            start_install = true;
                                        }
                                    } else if let Some(release) = &self.update_release {
                                        ui.add(egui::Label::new(
                                            RichText::new(format!(
                                                "Seshat {} is available.",
                                                release.version
                                            ))
                                            .size(11.5)
                                            .color(visuals.weak_text_color()),
                                        ));
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            if update_primary_button(
                                                ui,
                                                "Download update",
                                                self.dark,
                                            )
                                            .clicked()
                                            {
                                                download_update = true;
                                            }
                                            if !release.html_url.is_empty()
                                                && ui.link("Release notes").clicked()
                                            {
                                                ctx.open_url(OpenUrl::new_tab(
                                                    release.html_url.clone(),
                                                ));
                                            }
                                        });
                                    } else {
                                        ui.add(egui::Label::new(
                                            RichText::new(if self.update_message.is_empty() {
                                                "Check GitHub for a newer release."
                                            } else {
                                                &self.update_message
                                            })
                                            .size(11.5)
                                            .color(visuals.weak_text_color()),
                                        ));
                                    }
                                    if let Some(error) = &self.update_error {
                                        ui.add_space(6.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(error)
                                                    .size(11.0)
                                                    .color(Color32::from_rgb(226, 112, 112)),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(12.0);
                                    ui.add(egui::Label::new(
                                        RichText::new("Guided tour").size(13.0).strong(),
                                    ));
                                    ui.add(egui::Label::new(
                                        RichText::new(
                                            "Walk through adding channels, downloads, playback, and settings again.",
                                        )
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                    ).wrap());
                                    ui.add_space(6.0);
                                    if ui.button("Replay guided tour").clicked() {
                                        replay_tour = true;
                                    }
                                }
                            }
                        },
                    );
                });
            });

        if choose_folder {
            let mut dialog = rfd::FileDialog::new();
            if self.data_dir.is_dir() {
                dialog = dialog.set_directory(&self.data_dir);
            }
            if let Some(path) = dialog.pick_folder() {
                self.data_dir = path;
                self.persist_settings();
                self.reload(true);
            }
        }
        if use_default {
            let path = PathBuf::from(DEFAULT_DATA_DIR);
            if path != self.data_dir {
                self.data_dir = path;
                self.persist_settings();
                self.reload(true);
            }
        }
        if open_cache {
            open_folder(&self.cache_dir);
        }
        if clear_cache {
            match clear_cached_images(&self.cache_dir) {
                Ok(()) => {
                    self.cache_size = 0;
                    self.cache_size_check = None;
                    self.cache_size_checked = Instant::now();
                    self.notify("Cached images cleared");
                }
                Err(error) => self.notify(error),
            }
        }
        if clear_resume {
            match clear_resume_history(&self.cache_dir) {
                Ok(()) => self.notify("Resume history cleared"),
                Err(error) => self.notify(error),
            }
        }
        if replay_tour {
            self.settings_open = false;
            self.start_tour();
        }
        if check_updates {
            self.start_update_check(true);
        }
        if download_update {
            self.start_update_download();
        }
        if start_install {
            self.install_update(ctx);
        }
        if verify_archive {
            self.start_verify();
        }
        if deep_verify_archive {
            self.start_deep_verify();
        }
        if start_migration {
            self.start_migration();
        }
        if let Some((url, cause)) = retry_download {
            self.begin_download_caused(&url, true, Some(&cause));
        }
        if let Some(url) = dismiss_download {
            self.ledger.dismiss(&url);
            self.notify("Removed from the attention queue.");
        }
        if copy_diagnostics {
            ctx.copy_text(self.diagnostics_text());
            self.notify("Diagnostics copied to the clipboard.");
        }
        if export_diagnostics {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("seshat-diagnostics.txt")
                .save_file()
            {
                match fs::write(&path, self.diagnostics_text()) {
                    Ok(()) => self.notify(format!("Diagnostics written to {}.", path.display())),
                    Err(error) => self.notify(format!("Could not write diagnostics: {error}")),
                }
            }
        }
        if close {
            self.settings_open = false;
        }
    }

    fn poll_download_tasks(&mut self, ctx: &egui::Context) {
        let mut active = false;

        if let Some(mut task) = self.install_task.take() {
            active = true;
            let mut finished = None;
            while let Ok(event) = task.receiver.try_recv() {
                match event {
                    downloader::InstallEvent::Progress(progress, message) => {
                        task.progress = progress;
                        task.message = message;
                    }
                    downloader::InstallEvent::Done(result) => {
                        finished = Some(result);
                        break;
                    }
                }
            }
            if let Some(result) = finished {
                match result {
                    Ok(path) => {
                        match task.tool {
                            downloader::Tool::Downloader => self.downloader_exe = Some(path),
                            downloader::Tool::Ffmpeg => self.ffmpeg_exe = Some(path),
                        }
                        self.notify(format!("{} is ready.", task.tool.label()));
                    }
                    Err(error) => self.notify(error),
                }
            } else {
                self.install_task = Some(task);
            }
        }

        if let Some(mut task) = self.run_task.take() {
            active = true;
            let mut finished = None;
            while let Ok(event) = task.receiver.try_recv() {
                match event {
                    downloader::RunEvent::Progress(progress, message) => {
                        task.progress = progress;
                        task.message = message;
                    }
                    downloader::RunEvent::Done(result) => {
                        finished = Some(result);
                        break;
                    }
                }
            }
            if let Some(result) = finished {
                match result {
                    Ok(target) => {
                        let channel_id = target
                            .file_name()
                            .map(|name| name.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let channel_name = self
                            .catalog
                            .channel(&channel_id)
                            .map(|channel| channel.name.clone())
                            .unwrap_or_else(|| channel_id.clone());
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            Some(channel_id.clone()),
                            Some(channel_name.clone()),
                            task.convert,
                            ledger::LedgerStatus::Downloaded,
                            "Downloaded",
                        );
                        let archival = task.convert || self.archival_channels.contains(&channel_id);
                        if archival {
                            if let Some(ffmpeg) = self.ffmpeg_exe.clone() {
                                self.notify("Download complete. Converting temporary streams...");
                                self.convert_task = Some(ConvertTask {
                                    receiver: downloader::start_conversion(
                                        self.data_dir.clone(),
                                        task.started,
                                        ffmpeg,
                                        true,
                                        self.archive_format,
                                    ),
                                    progress: 0.0,
                                    message: "Preparing conversion...".to_owned(),
                                    started: Instant::now(),
                                    since_epoch: manifest::now_epoch(),
                                    channel_id: Some(channel_id),
                                    channel_name: Some(channel_name),
                                    ledger_id: task.ledger_id.clone(),
                                    url: task.url.clone(),
                                });
                            } else {
                                self.ledger.finish(
                                    &task.ledger_id,
                                    &task.url,
                                    Some(channel_id),
                                    Some(channel_name),
                                    true,
                                    ledger::LedgerStatus::Failed,
                                    "FFmpeg was not found, so the download was not archived",
                                );
                                self.notify(
                                    "Download complete. FFmpeg was not found, so streams were not converted.",
                                );
                                self.reload(false);
                            }
                        } else {
                            self.notify("Download complete.");
                            self.reload(false);
                        }
                    }
                    Err(error) => {
                        let message = friendly_download_error(error);
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            None,
                            None,
                            task.convert,
                            ledger::LedgerStatus::Failed,
                            message.clone(),
                        );
                        self.notify(message);
                        self.reload(false);
                    }
                }
            } else {
                self.run_task = Some(task);
            }
        }

        if let Some(mut task) = self.convert_task.take() {
            active = true;
            let mut finished = None;
            while let Ok(event) = task.receiver.try_recv() {
                match event {
                    downloader::ConvertEvent::Progress(progress, message) => {
                        task.progress = progress;
                        task.message = message;
                    }
                    downloader::ConvertEvent::Done(result) => {
                        finished = Some(result);
                        break;
                    }
                }
            }
            if let Some(result) = finished {
                let channel_name = task.channel_name.clone();
                let channel_id = task.channel_id.clone();
                match result {
                    Ok(0) => {
                        if let Some(name) = channel_name.clone() {
                            self.notify(format!("{name}: no temporary streams needed conversion."));
                        } else {
                            self.notify("Download complete. No new streams needed conversion.");
                        }
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            channel_id,
                            channel_name,
                            true,
                            ledger::LedgerStatus::Downloaded,
                            "Downloaded; no conversion was needed",
                        );
                    }
                    Ok(count) => {
                        if let Some(name) = channel_name.clone() {
                            self.notify(format!(
                                "Archived {count} {} for {name}; temporary files removed.",
                                if count == 1 { "stream" } else { "streams" }
                            ));
                        } else {
                            self.notify(format!(
                                "Archived {count} {} with metadata and subtitles.",
                                if count == 1 { "stream" } else { "streams" }
                            ));
                        }
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            channel_id.clone(),
                            channel_name,
                            true,
                            ledger::LedgerStatus::Converted,
                            format!("Converted {count} stream(s)"),
                        );
                        if let Some(channel_id) = channel_id {
                            self.pending_transform = Some((channel_id, task.since_epoch));
                        }
                    }
                    Err(error) => {
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            channel_id,
                            channel_name,
                            true,
                            ledger::LedgerStatus::Failed,
                            error.clone(),
                        );
                        self.notify(error);
                    }
                }
                self.reload(false);
                self.start_next_update();
            } else {
                self.convert_task = Some(task);
            }
        }

        if let Some(mut task) = self.migration_task.take() {
            active = true;
            let mut finished = None;
            while let Ok(event) = task.receiver.try_recv() {
                match event {
                    downloader::ConvertEvent::Progress(progress, message) => {
                        task.progress = progress;
                        task.message = message;
                    }
                    downloader::ConvertEvent::Done(result) => {
                        finished = Some(result);
                        break;
                    }
                }
            }
            if let Some(result) = finished {
                match result {
                    Ok(0) => self.notify("All archived videos already use the selected format."),
                    Ok(count) => self.notify(format!(
                        "Converted {count} archived {}.",
                        if count == 1 { "video" } else { "videos" }
                    )),
                    Err(error) => self.notify(error),
                }
                self.reload(false);
                self.start_next_update();
            } else {
                self.migration_task = Some(task);
            }
        }

        if let Some(mut task) = self.update_task.take() {
            active = true;
            let mut finished = None;
            while let Ok(event) = task.receiver.try_recv() {
                match event {
                    downloader::UpdateEvent::Status(message) => task.message = message,
                    downloader::UpdateEvent::Done(result) => {
                        finished = Some(result);
                        break;
                    }
                }
            }
            if let Some(result) = finished {
                match result {
                    Ok(0) => {
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            Some(task.channel_id.clone()),
                            Some(task.channel_name.clone()),
                            task.convert,
                            ledger::LedgerStatus::Downloaded,
                            "Checked; already up to date",
                        );
                        self.notify(format!("{} is up to date.", task.channel_name));
                    }
                    Ok(count) => {
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            Some(task.channel_id.clone()),
                            Some(task.channel_name.clone()),
                            task.convert,
                            ledger::LedgerStatus::Converted,
                            format!("Archived {count} new stream(s)"),
                        );
                        if count > 0 {
                            self.pending_transform =
                                Some((task.channel_id.clone(), task.since_epoch));
                        }
                        self.notify(format!(
                            "Updated {}; archived {count} new {}.",
                            task.channel_name,
                            if count == 1 { "stream" } else { "streams" }
                        ));
                    }
                    Err(error) => {
                        let message = friendly_download_error(error);
                        self.ledger.finish(
                            &task.ledger_id,
                            &task.url,
                            Some(task.channel_id.clone()),
                            Some(task.channel_name.clone()),
                            task.convert,
                            ledger::LedgerStatus::Failed,
                            message.clone(),
                        );
                        self.notify(format!("{}: {}", task.channel_name, message));
                    }
                }
                self.reload(false);
                self.start_next_update();
            } else {
                self.update_task = Some(task);
            }
        }

        if active {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else {
            self.start_next_update();
        }
    }

    fn poll_update_tasks(&mut self, ctx: &egui::Context) {
        let mut active = false;

        if self.update_check.is_some() {
            active = true;
            let result = match self
                .update_check
                .as_ref()
                .map(|receiver| receiver.try_recv())
            {
                Some(Ok(result)) => Some(result),
                Some(Err(TryRecvError::Disconnected)) => {
                    Some(Err("The update check stopped unexpectedly.".to_owned()))
                }
                Some(Err(TryRecvError::Empty)) | None => None,
            };
            if let Some(result) = result {
                self.update_check = None;
                self.update_checking = false;
                let manual = self.update_manual;
                self.update_manual = false;
                match result {
                    Ok(Some(release)) => {
                        self.update_release = Some(release);
                        self.update_dismissed = false;
                        self.update_error = None;
                        self.update_message.clear();
                    }
                    Ok(None) => {
                        self.update_release = None;
                        self.update_error = None;
                        self.update_message = "You're on the latest version.".to_owned();
                    }
                    Err(error) => {
                        if manual {
                            self.update_error = Some(error);
                            self.update_message.clear();
                        }
                    }
                }
            }
        }

        if self.update_download.is_some() {
            active = true;
            let mut finished = None;
            if let Some(receiver) = self.update_download.as_ref() {
                while let Ok(event) = receiver.try_recv() {
                    match event {
                        update::DownloadEvent::Progress(progress, message) => {
                            self.update_progress = progress;
                            self.update_message = message;
                        }
                        update::DownloadEvent::Done(result) => {
                            finished = Some(result);
                            break;
                        }
                    }
                }
            }
            if let Some(result) = finished {
                self.update_download = None;
                self.update_dismissed = false;
                match result {
                    Ok(path) => {
                        self.update_progress = 1.0;
                        self.update_message = "Update downloaded. Restart to finish.".to_owned();
                        self.update_error = None;
                        self.update_ready = Some(path);
                    }
                    Err(error) => {
                        self.update_error = Some(error);
                        self.update_message.clear();
                    }
                }
            }
        }

        if active {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        if self.update_checking || self.update_download.is_some() || self.update_ready.is_some() {
            return;
        }
        self.update_check = Some(update::start_check());
        self.update_checking = true;
        self.update_manual = manual;
        self.update_error = None;
        if manual {
            self.update_message = "Checking for updates...".to_owned();
        }
    }

    fn start_update_download(&mut self) {
        if self.update_download.is_some() {
            return;
        }
        let Some(release) = self.update_release.clone() else {
            return;
        };
        self.update_error = None;
        self.update_ready = None;
        self.update_progress = 0.0;
        self.update_message = "Starting update...".to_owned();
        self.update_download = Some(update::start_download(release));
    }

    fn install_update(&mut self, ctx: &egui::Context) {
        let Some(path) = self.update_ready.clone() else {
            return;
        };
        match update::install_and_restart(&path) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(error) => {
                self.update_error = Some(error);
                self.update_message.clear();
            }
        }
    }

    fn update_banner(&mut self, ctx: &egui::Context) {
        if self.tour_active
            || self.settings_open
            || self.download_open
            || self.channel_settings.is_some()
            || self.reason_edit.is_some()
            || self.delete_channel.is_some()
            || self.update_dismissed
        {
            return;
        }
        let Some(release) = self.update_release.clone() else {
            return;
        };
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let error = self.update_error.clone();
        let ready = self.update_ready.is_some();
        let downloading = self.update_download.is_some();
        let progress = self.update_progress;
        let message = self.update_message.clone();
        let dark = self.dark;
        let mut dismiss = false;
        let mut download = false;
        let mut install = false;
        let mut notes = false;

        egui::Area::new(egui::Id::unique("seshat-update-banner"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(14.0)
                    .inner_margin(Margin::symmetric(16, 14))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    ))
                    .show(ui, |ui| {
                        ui.set_width(330.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(
                                RichText::new("Update available").size(15.0).strong(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if modal_close_button(ui).on_hover_text("Dismiss").clicked() {
                                    dismiss = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "Seshat {} is available. You're using {}.",
                                    release.version,
                                    env!("CARGO_PKG_VERSION")
                                ))
                                .size(11.5)
                                .color(visuals.weak_text_color()),
                            )
                            .wrap(),
                        );
                        ui.add_space(8.0);
                        if downloading {
                            thin_progress_bar(ui, progress, &message, None);
                        } else if ready {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Ready to install. Seshat will restart.")
                                        .size(11.5)
                                        .color(visuals.weak_text_color()),
                                )
                                .wrap(),
                            );
                            ui.add_space(7.0);
                            if update_primary_button(ui, "Restart and update", dark).clicked() {
                                install = true;
                            }
                        } else {
                            ui.horizontal(|ui| {
                                if update_primary_button(ui, "Update now", dark).clicked() {
                                    download = true;
                                }
                                if ui.link("Release notes").clicked() {
                                    notes = true;
                                }
                            });
                        }
                        if let Some(error) = &error {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(error)
                                        .size(11.0)
                                        .color(Color32::from_rgb(226, 112, 112)),
                                )
                                .wrap(),
                            );
                        }
                    });
            });

        if dismiss {
            self.update_dismissed = true;
        }
        if download {
            self.start_update_download();
        }
        if install {
            self.install_update(ctx);
        }
        if notes {
            ctx.open_url(OpenUrl::new_tab(release.html_url));
        }
    }

    fn enqueue_auto_updates(&mut self, announce: bool) {
        if self.downloader_exe.is_none() {
            if announce {
                self.notify(
                    "Auto-update needs PatreonDownloader. Open the download modal to install it.",
                );
            }
            return;
        }
        let ids = self
            .catalog
            .channels
            .iter()
            .filter(|channel| {
                self.auto_update_channels.contains(&channel.id)
                    && !channel.patreon_url.trim().is_empty()
            })
            .map(|channel| channel.id.clone())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            if announce {
                self.notify("No channels have auto-update enabled.");
            }
            return;
        }
        let running = self
            .update_task
            .as_ref()
            .map(|task| task.channel_id.clone());
        for id in ids {
            if running.as_deref() == Some(id.as_str()) || self.update_queue.contains(&id) {
                continue;
            }
            self.update_queue.push_back(id);
        }
        self.start_next_update();
    }

    fn begin_download(&mut self, url: &str, convert: bool) {
        self.begin_download_caused(url, convert, None);
    }

    fn begin_download_caused(&mut self, url: &str, convert: bool, cause_row: Option<&str>) {
        let url = url.trim().to_owned();
        if url.is_empty() {
            return;
        }
        if self.run_task.is_some()
            || self.convert_task.is_some()
            || self.update_task.is_some()
            || self.migration_task.is_some()
        {
            self.notify("Another download is still running.");
            return;
        }
        let Some(exe) = self.downloader_exe.clone() else {
            self.notify("PatreonDownloader is not installed yet.");
            return;
        };
        let _ = fs::create_dir_all(&self.data_dir);
        let known_channels = self
            .catalog
            .channels
            .iter()
            .map(|channel| (channel.id.clone(), channel.name.clone()))
            .collect();
        let caused_by = cause_row.and_then(|id| self.ledger.cause_for(id, "retry-handler"));
        let ledger_id = self.ledger.start_caused(&url, convert, caused_by);
        self.notify("Starting download...");
        self.run_task = Some(RunTask {
            receiver: downloader::start_download(
                exe,
                url.clone(),
                self.data_dir.clone(),
                known_channels,
            ),
            convert,
            started: SystemTime::now(),
            eta_started: Instant::now(),
            progress: 0.0,
            message: "Starting PatreonDownloader...".to_owned(),
            ledger_id,
            url,
        });
    }

    fn start_next_update(&mut self) {
        if self.update_task.is_some()
            || self.run_task.is_some()
            || self.convert_task.is_some()
            || self.install_task.is_some()
            || self.migration_task.is_some()
        {
            return;
        }
        while let Some(id) = self.update_queue.pop_front() {
            let Some(channel) = self.catalog.channel(&id).cloned() else {
                continue;
            };
            if channel.patreon_url.trim().is_empty() {
                continue;
            }
            let Some(exe) = self.downloader_exe.clone() else {
                continue;
            };
            let convert = self.archival_channels.contains(&id);
            let ffmpeg = if convert {
                self.ffmpeg_exe.clone()
            } else {
                None
            };
            let channel_path = self.data_dir.join(&channel.id);
            let url = channel_posts_url(&channel.patreon_url);
            let ledger_id = self.ledger.start(&url, convert);
            let receiver = downloader::start_channel_update(
                exe,
                url.clone(),
                channel_path,
                ffmpeg,
                convert,
                self.archive_format,
            );
            self.update_task = Some(UpdateTask {
                channel_id: id,
                channel_name: channel.name.clone(),
                receiver,
                message: "Checking for new releases...".to_owned(),
                ledger_id,
                url,
                since_epoch: manifest::now_epoch(),
                convert,
            });
            self.notify(format!("Checking {} for new releases...", channel.name));
            return;
        }
    }

    fn poll_catalog_load(&mut self, ctx: &egui::Context) {
        let result = self
            .catalog_load
            .as_ref()
            .map(|receiver| receiver.try_recv());
        match result {
            Some(Ok(Ok(catalog))) => {
                self.catalog = catalog;
                self.catalog_loading = false;
                self.catalog_load = None;
                self.category_cache.clear();
                self.filter_cache = None;
                self.health_cache = None;
                self.watch_view_cache = None;
                self.error = None;
                self.last_scan = SystemTime::now();
                self.manifests.sync_catalog(&self.catalog);
                if let Some((channel_id, since)) = self.pending_transform.take() {
                    self.manifests.note_conversion(
                        &self.catalog,
                        &channel_id,
                        since,
                        manifest::TRANSFORM_COMMAND,
                    );
                }
                bench_write(
                    "bench-catalog-meta.txt",
                    &format!(
                        "channels={}\nposts={}\nvideos={}\n",
                        self.catalog.channels.len(),
                        self.catalog.posts.len(),
                        self.catalog.videos().count()
                    ),
                );
                write_ready_marker();
                ctx.request_repaint();
            }
            Some(Ok(Err(error))) => {
                self.catalog = Catalog::default();
                self.catalog_loading = false;
                self.catalog_load = None;
                self.category_cache.clear();
                self.filter_cache = None;
                self.health_cache = None;
                self.error = Some(error.clone());
                self.notify(error);
            }
            Some(Err(TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.catalog_loading = false;
                self.catalog_load = None;
                self.notify("Could not finish loading the archive.");
            }
            None => {}
        }
    }

    fn refresh_health_cache(&mut self, force: bool) {
        if !force {
            if let Some(cache) = &self.health_cache {
                if cache.checked.elapsed() < Duration::from_secs(15) {
                    return;
                }
            }
        }
        let now = manifest::now_epoch();
        let stale = self
            .catalog
            .channels
            .iter()
            .filter(|channel| self.auto_update_channels.contains(&channel.id))
            .filter_map(|channel| {
                let last = self.ledger.last_success_for_channel(&channel.id);
                let age = last
                    .as_ref()
                    .map(|entry| now.saturating_sub(entry.at))
                    .unwrap_or(u64::MAX);
                (age > 7 * 86_400).then(|| (channel.name.clone(), last.map(|entry| entry.at)))
            })
            .collect::<Vec<_>>();
        self.health_cache = Some(HealthCache {
            checked: Instant::now(),
            quarantine: count_quarantine_files(&self.data_dir),
            stale,
        });
    }

    fn start_verify(&mut self) {
        if self.verify_task.is_some() {
            self.notify("Verification is already running.");
            return;
        }
        if self.catalog.posts.is_empty() {
            self.notify("There is nothing in the archive to verify.");
            return;
        }
        self.verify_mode = VerifyMode::Files;
        self.verify_progress = Some((0, 0, String::new()));
        self.verify_task = Some(manifest::start_verify(
            self.manifests.clone(),
            self.catalog.clone(),
        ));
        self.notify("Verifying archive files...");
    }

    fn start_deep_verify(&mut self) {
        if self.verify_task.is_some() {
            self.notify("Verification is already running.");
            return;
        }
        self.verify_mode = VerifyMode::Sources;
        self.verify_progress = Some((0, 0, String::new()));
        self.verify_task = Some(manifest::start_deep_verify(
            self.manifests.clone(),
            self.data_dir.clone(),
        ));
        self.notify("Checking the archive against the raw Patreon JSON...");
    }

    fn start_migration(&mut self) {
        if self.migration_task.is_some() {
            self.notify("Archive conversion is already running.");
            return;
        }
        if self.run_task.is_some() || self.convert_task.is_some() || self.update_task.is_some() {
            self.notify("Wait for the current download or conversion to finish first.");
            return;
        }
        if self.install_task.is_some() {
            self.notify("Wait for the tool installation to finish first.");
            return;
        }
        let Some(ffmpeg) = self.ffmpeg_exe.clone() else {
            self.notify("Install FFmpeg before converting archived videos.");
            return;
        };
        let mut files = self
            .catalog
            .posts
            .iter()
            .filter_map(|post| post.video_path.clone())
            .filter(|path| {
                path.extension().is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("mp4") || extension.eq_ignore_ascii_case("mkv")
                })
            })
            .collect::<Vec<_>>();
        files.sort();
        files.dedup();
        if files.is_empty() {
            self.notify("There are no archived videos to convert.");
            return;
        }
        self.stop_video();
        self.migration_task = Some(MigrationTask {
            receiver: downloader::start_archive_migration(files, ffmpeg, self.archive_format),
            progress: 0.0,
            message: "Preparing archive conversion...".to_owned(),
            started: Instant::now(),
        });
        self.notify(format!(
            "Converting archived videos to {}...",
            self.archive_format.label()
        ));
    }

    fn poll_verify(&mut self, ctx: &egui::Context) {
        let Some(receiver) = self.verify_task.take() else {
            return;
        };
        let mut done = false;
        loop {
            match receiver.try_recv() {
                Ok(manifest::VerifyEvent::Progress {
                    checked,
                    total,
                    path,
                }) => {
                    self.verify_progress = Some((checked, total, path));
                }
                Ok(manifest::VerifyEvent::Done { report, store }) => {
                    self.manifests = store;
                    self.watch_view_cache = None;
                    self.notify(report.summary());
                    self.last_verify = Some(report);
                    self.health_cache = None;
                    self.verify_progress = None;
                    done = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.notify("Verification stopped unexpectedly.");
                    self.verify_progress = None;
                    done = true;
                    break;
                }
            }
        }
        if !done {
            ctx.request_repaint_after(Duration::from_millis(150));
            self.verify_task = Some(receiver);
        }
    }

    fn poll_cache_size(&mut self, ctx: &egui::Context) {
        let result = self
            .cache_size_check
            .as_ref()
            .map(|receiver| receiver.try_recv());
        match result {
            Some(Ok(size)) => {
                self.cache_size = size;
                self.cache_size_check = None;
                self.cache_size_checked = Instant::now();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.cache_size_check = None;
                self.cache_size_checked = Instant::now();
            }
            Some(Err(TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
            None => {}
        }
    }

    fn poll_patreon_login(&mut self, ctx: &egui::Context) {
        let Some(receiver) = self.patreon_login_check.as_ref() else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.patreon_login_check = None;
                self.patreon_status_checked = Instant::now();
                if let Ok(signed_in) = result {
                    self.patreon_signed_in = signed_in;
                }
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            Err(TryRecvError::Disconnected) => {
                self.patreon_login_check = None;
                self.patreon_status_checked = Instant::now();
            }
        }
    }

    fn download_modal(&mut self, ctx: &egui::Context) {
        if !self.download_open {
            return;
        }
        if self.patreon_login_check.is_none()
            && self.patreon_status_checked.elapsed() >= Duration::from_secs(5)
        {
            self.patreon_status_checked = Instant::now();
            self.patreon_login_check = Some(browser::start_saved_login_check());
        }
        ctx.request_repaint_after(if self.patreon_login_check.is_some() {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(5)
        });
        let reset_scroll = self.download_scroll_reset;
        self.download_scroll_reset = false;

        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let github_mark = self.github_mark.clone();
        let installed = self.downloader_exe.clone();
        let ffmpeg = self.ffmpeg_exe.clone();
        let mut url = self.download_url.clone();
        let mut convert = self.download_convert;
        let content = ctx.content_rect();
        let modal_width = (content.width() - 80.0).clamp(420.0, 820.0);
        let body_height = (content.height() - 190.0).clamp(260.0, 640.0);

        let channels: Vec<(String, String, String, usize)> = {
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for post in &self.catalog.posts {
                *counts.entry(post.channel_id.as_str()).or_default() += 1;
            }
            self.catalog
                .channels
                .iter()
                .map(|channel| {
                    (
                        channel.id.clone(),
                        channel.name.clone(),
                        channel.handle.clone(),
                        counts.get(channel.id.as_str()).copied().unwrap_or(0),
                    )
                })
                .collect()
        };

        let mut close = false;
        let mut install = None;
        let mut start_download = false;
        let mut open_github = false;
        let mut open_ffmpeg = false;
        let mut sign_in = false;
        let mut forget_sign_in = false;
        let mut open_channel_settings = None;

        egui::Modal::new(egui::Id::unique("seshat-download-modal"))
            .backdrop_color(Color32::from_black_alpha(185))
            .frame(
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(16.0)
                    .inner_margin(Margin::symmetric(24, 20))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    )),
            )
            .show(ctx, |ui| {
                ui.set_width(modal_width);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(
                            RichText::new("Download from Patreon").size(24.0).strong(),
                        ));
                        ui.add(egui::Label::new(
                            RichText::new("Add a creator's posts, videos, and metadata to your archive.")
                                .size(11.5)
                                .color(visuals.weak_text_color()),
                        ));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if modal_close_button(ui).on_hover_text("Close").clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(12.0);

                ui.allocate_ui_with_layout(
                    Vec2::new(modal_width, body_height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(modal_width);
                        let mut modal_scroll = ScrollArea::vertical()
                            .id_salt("download-modal-body")
                            .max_height(body_height)
                            .auto_shrink([false, false]);
                        if reset_scroll {
                            modal_scroll = modal_scroll.vertical_scroll_offset(0.0);
                        }
                        modal_scroll.show(ui, |ui| {
                        if installed.is_some() {
                            Frame::NONE
                                .fill(visuals.faint_bg_color)
                                .corner_radius(12.0)
                                .inner_margin(Margin::symmetric(14, 12))
                                .stroke(Stroke::new(
                                    1.0,
                                    visuals.widgets.noninteractive.bg_stroke.color,
                                ))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(egui::Label::new(
                                        RichText::new("Patreon link").size(13.0).strong(),
                                    ));
                                    ui.add_space(5.0);
                                    let url_response = ui.add_sized(
                                        [ui.available_width(), 38.0],
                                        TextEdit::singleline(&mut url)
                                            .hint_text(
                                                "https://www.patreon.com/creator or a post URL",
                                            )
                                            .margin(Margin::symmetric(12, 9)),
                                    );
                                    if reset_scroll {
                                        url_response.request_focus();
                                    }
                                    ui.add_space(5.0);
                                    let valid = is_patreon_url(&url);
                                    if !url.trim().is_empty() && !valid {
                                        ui.colored_label(
                                            Color32::from_rgb(226, 112, 112),
                                            RichText::new(
                                                "Enter a patreon.com creator page or post URL.",
                                            )
                                            .size(11.0),
                                        );
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    "Paste a post URL or the creator's home page to fetch its available content.",
                                                )
                                                .size(11.0)
                                                .color(visuals.weak_text_color()),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    ui.add_space(8.0);
                                    note_box(
                                        ui,
                                        &visuals,
                                        &format!(
                                            "Patreon videos are temporary HLS streams. Convert them to {} for a permanent archive; temporary playlists are removed after successful conversion.",
                                            self.archive_format.target_label()
                                        ),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.checkbox(
                                            &mut convert,
                                            format!(
                                                "Convert streams to {} for archival",
                                                self.archive_format.target_label()
                                            ),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if self.patreon_signed_in {
                                                    ui.add(egui::Label::new(
                                                        RichText::new("Signed in to Patreon")
                                                            .size(11.0)
                                                            .color(Color32::from_rgb(74, 222, 128)),
                                                    ));
                                                } else if ui
                                                    .link("Patreon sign-in")
                                                    .on_hover_text(
                                                        "Sign in once and store the session locally",
                                                    )
                                                    .clicked()
                                                {
                                                    sign_in = true;
                                                }
                                            },
                                        );
                                    });
                                    if convert && ffmpeg.is_none() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    "FFmpeg is required for conversion. Install it in Setup & tools.",
                                                )
                                                .size(10.5)
                                                .color(Color32::from_rgb(226, 112, 112)),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    ui.add_space(9.0);
                                    let can_download = valid
                                        && !url.trim().is_empty()
                                        && self.run_task.is_none()
                                        && self.convert_task.is_none()
                                        && self.update_task.is_none()
                                        && (!convert || ffmpeg.is_some());
                                    let (fill, text_color) = if self.dark {
                                        (Color32::WHITE, Color32::BLACK)
                                    } else {
                                        (Color32::from_rgb(24, 24, 24), Color32::WHITE)
                                    };
                                    let button = egui::Button::new(
                                        RichText::new(if self.run_task.is_some() {
                                            "Downloading..."
                                        } else {
                                            "Download to archive"
                                        })
                                        .size(13.0)
                                        .strong()
                                        .color(text_color),
                                    )
                                    .fill(fill)
                                    .corner_radius(8.0)
                                    .min_size(Vec2::new(ui.available_width(), 38.0));
                                    if ui.add_enabled(can_download, button).clicked() {
                                        start_download = true;
                                    }
                                });
                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(12.0);
                        }
                        let mut setup_ui = |ui: &mut Ui| {
                            download_hero(ui, installed.is_some(), &github_mark, &mut open_github);
                            ui.add_space(12.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "PatreonDownloader fetches Patreon's temporary video streams along with post metadata, descriptions, embeds, campaign images, and JSON. It can download a single post or an entire creator page.",
                                    )
                                    .size(12.5)
                                    .color(visuals.weak_text_color()),
                                )
                                .wrap(),
                            );

                            if installed.is_none() {
                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    let (fill, text_color) = if self.dark {
                                        (Color32::WHITE, Color32::BLACK)
                                    } else {
                                        (Color32::from_rgb(24, 24, 24), Color32::WHITE)
                                    };
                                    let enabled = self.install_task.is_none();
                                    let button = egui::Button::new(
                                        RichText::new("Download latest release")
                                            .size(13.0)
                                            .strong()
                                            .color(text_color),
                                    )
                                    .fill(fill)
                                    .corner_radius(8.0)
                                    .min_size(Vec2::new(190.0, 36.0));
                                    if ui.add_enabled(enabled, button).clicked() {
                                        install = Some(downloader::Tool::Downloader);
                                    }
                                    if github_button(ui, &github_mark)
                                        .on_hover_text("Open AlexCSDev/PatreonDownloader on GitHub")
                                        .clicked()
                                    {
                                        open_github = true;
                                    }
                                    ui.hyperlink_to(
                                        RichText::new("AlexCSDev/PatreonDownloader").size(11.5),
                                        downloader::DOWNLOADER_REPO,
                                    );
                                });
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "The tool is MIT licensed and installed into Seshat's tools folder. Temporary streams should be converted before Patreon's links expire.",
                                        )
                                        .size(11.0)
                                        .color(visuals.weak_text_color()),
                                    )
                                    .wrap(),
                                );
                            } else {
                                ui.add_space(12.0);
                                Frame::NONE
                                    .fill(visuals.faint_bg_color)
                                    .corner_radius(10.0)
                                    .inner_margin(Margin::symmetric(12, 9))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.colored_label(
                                                Color32::from_rgb(105, 196, 128),
                                                RichText::new("?").size(12.0),
                                            );
                                            ui.add(egui::Label::new(
                                                RichText::new("PatreonDownloader is installed")
                                                    .size(12.5),
                                            ));
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if ui.button("Update").clicked()
                                                        && self.install_task.is_none()
                                                    {
                                                        install = Some(
                                                            downloader::Tool::Downloader,
                                                        );
                                                    }
                                                },
                                            );
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    installed
                                                        .as_ref()
                                                        .map(|path| path.display().to_string())
                                                        .unwrap_or_default(),
                                                )
                                                .monospace()
                                                .size(10.0)
                                                .color(visuals.weak_text_color()),
                                            )
                                            .truncate(),
                                        );
                                    });
                            }

                            ui.add_space(10.0);
                            if let Some(path) = &ffmpeg {
                                ui.horizontal(|ui| {
                                    ui.colored_label(
                                        Color32::from_rgb(105, 196, 128),
                                        RichText::new("?").size(12.0),
                                    );
                                    ui.add(egui::Label::new(
                                        RichText::new("FFmpeg is ready").size(11.5),
                                    ));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(path.display().to_string())
                                                .monospace()
                                                .size(10.0)
                                                .color(visuals.weak_text_color()),
                                        )
                                        .truncate(),
                                    );
                                });
                            } else {
                                ui.horizontal(|ui| {
                                    ui.colored_label(
                                        Color32::from_rgb(226, 112, 112),
                                        RichText::new("FFmpeg is not installed.").size(11.5),
                                    );
                                    let enabled = !matches!(
                                        &self.install_task,
                                        Some(task) if task.tool == downloader::Tool::Ffmpeg
                                    );
                                    if ui
                                        .add_enabled(enabled, egui::Button::new("Install FFmpeg"))
                                        .clicked()
                                    {
                                        install = Some(downloader::Tool::Ffmpeg);
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "FFmpeg by the FFmpeg team ? Windows builds by BtbN",
                                            )
                                            .size(10.5)
                                            .color(visuals.weak_text_color()),
                                        )
                                        .wrap(),
                                    );
                                    ui.hyperlink_to("ffmpeg.org", downloader::FFMPEG_SITE);
                                    if ui
                                        .link("source")
                                        .on_hover_text("BtbN/FFmpeg-Builds on GitHub")
                                        .clicked()
                                    {
                                        open_ffmpeg = true;
                                    }
                                });
                            }

                            if let Some(task) = &self.install_task {
                                ui.add_space(10.0);
                                let eta = format_eta(task.progress, task.started);
                                thin_progress_bar(
                                    ui,
                                    task.progress,
                                    &format!("{}: {}", task.tool.label(), task.message),
                                    eta.as_deref(),
                                );
                            }

                            ui.add_space(12.0);
                            ui.separator();
                            ui.add_space(10.0);
                            ui.add(egui::Label::new(
                                RichText::new("Patreon sign-in").size(12.5).strong(),
                            ));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if self.patreon_signed_in {
                                        "Patreon is connected. Downloads reuse the saved Chrome session in %APPDATA%\\SeshatArchive\\browser-profile."
                                    } else {
                                        "Sign in once to save your Patreon session locally. Chrome encrypts the cookies in an isolated profile under %APPDATA%\\SeshatArchive\\browser-profile, and normal downloads run Chrome in the background without opening a window."
                                    })
                                    .size(10.5)
                                    .color(visuals.weak_text_color()),
                                )
                                .wrap(),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if self.patreon_signed_in {
                                    signed_in_badge(ui);
                                    ui.add_space(6.0);
                                    if sign_out_button(ui).clicked() {
                                        forget_sign_in = true;
                                    }
                                } else if ui.button("Sign in to Patreon").clicked() {
                                    sign_in = true;
                                }
                            });
                        };

                        if installed.is_some() {
                            egui::CollapsingHeader::new("Setup & tools")
                                .default_open(false)
                                .show(ui, |ui| setup_ui(ui));
                            ui.add_space(12.0);
                        } else {
                            setup_ui(ui);
                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(12.0);
                        }

                        if let Some(task) = &self.run_task {
                            ui.add_space(8.0);
                            let eta = format_eta(task.progress, task.eta_started);
                            thin_progress_bar(
                                ui,
                                task.progress,
                                &task.message,
                                eta.as_deref(),
                            );
                        }

                        if let Some(task) = &self.convert_task {
                            ui.add_space(8.0);
                            let eta = format_eta(task.progress, task.started);
                            thin_progress_bar(
                                ui,
                                task.progress,
                                &task.message,
                                eta.as_deref(),
                            );
                        }

                        ui.add_space(16.0);
                        ui.separator();
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(
                                RichText::new("Archive channels").size(14.0).strong(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(egui::Label::new(
                                    RichText::new(format!(
                                        "{} {}",
                                        channels.len(),
                                        if channels.len() == 1 {
                                            "channel"
                                        } else {
                                            "channels"
                                        }
                                    ))
                                    .size(10.5)
                                    .color(visuals.weak_text_color()),
                                ));
                            });
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Open a channel's settings for archival, auto-update, or deletion.",
                                )
                                .size(11.0)
                                .color(visuals.weak_text_color()),
                            )
                            .wrap(),
                        );
                        ui.add_space(8.0);

                        if channels.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("No channels are loaded in this archive.")
                                        .size(12.0)
                                        .color(visuals.weak_text_color()),
                                )
                                .wrap(),
                            );
                        } else {
                            for (id, name, handle, posts) in &channels {
                                Frame::NONE
                                    .fill(visuals.widgets.inactive.bg_fill)
                                    .corner_radius(10.0)
                                    .inner_margin(Margin::symmetric(12, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (avatar, _) = ui.allocate_exact_size(
                                                Vec2::new(28.0, 28.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                avatar.center(),
                                                14.0,
                                                Color32::from_rgb(58, 58, 58),
                                            );
                                            ui.painter().text(
                                                avatar.center(),
                                                Align2::CENTER_CENTER,
                                                name.chars()
                                                    .next()
                                                    .unwrap_or('?')
                                                    .to_uppercase()
                                                    .to_string(),
                                                FontId::proportional(13.0),
                                                Color32::WHITE,
                                            );
                                            ui.add_space(4.0);
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 1.0;
                                                ui.add(egui::Label::new(
                                                    RichText::new(name).size(12.5).strong(),
                                                ));
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "{posts} posts ? {handle}"
                                                        ))
                                                        .size(10.5)
                                                        .color(visuals.weak_text_color()),
                                                    )
                                                    .truncate(),
                                                );
                                            });
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if cog_button(ui)
                                                        .on_hover_text("Channel settings")
                                                        .clicked()
                                                    {
                                                        open_channel_settings = Some(id.clone());
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(5.0);
                            }
                        }
                    });
                    },
                );
            });

        if sign_in {
            match browser::open_login() {
                Ok(()) => self.notify(
                    "Chrome opened for Patreon sign-in. Log in, then close the Chrome window.",
                ),
                Err(error) => self.notify(error),
            }
        }
        if forget_sign_in {
            match browser::forget_login() {
                Ok(()) => {
                    self.patreon_signed_in = false;
                    self.patreon_status_checked = Instant::now();
                    self.notify("Signed out of Patreon.");
                }
                Err(error) => self.notify(error),
            }
        }
        if self.download_url != url {
            self.download_url = url;
        }
        if self.download_convert != convert {
            self.download_convert = convert;
        }
        if let Some(tool) = install {
            if self.install_task.is_none() {
                self.install_task = Some(InstallTask {
                    tool,
                    receiver: downloader::start_install(tool),
                    started: Instant::now(),
                    progress: 0.0,
                    message: "Starting...".to_owned(),
                });
            }
        }
        if start_download {
            let url = self.download_url.clone();
            self.begin_download(&url, self.download_convert);
        }
        if open_github {
            ctx.open_url(OpenUrl::new_tab(downloader::DOWNLOADER_REPO));
        }
        if open_ffmpeg {
            ctx.open_url(OpenUrl::new_tab(downloader::FFMPEG_REPO));
        }
        if let Some(id) = open_channel_settings {
            self.channel_settings = Some(id);
            self.download_open = false;
        }
        if close {
            self.download_open = false;
        }
    }

    fn reason_modal(&mut self, ctx: &egui::Context) {
        let Some((post_id, channel_id, mut draft)) = self.reason_edit.take() else {
            return;
        };
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let mut save = false;
        let mut cancel = false;

        egui::Modal::new(egui::Id::unique("seshat-reason-modal"))
            .backdrop_color(Color32::from_black_alpha(185))
            .frame(
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(16.0)
                    .inner_margin(Margin::symmetric(24, 20))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    )),
            )
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(
                        RichText::new("Why this mattered").size(21.0).strong(),
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if modal_close_button(ui).on_hover_text("Close").clicked() {
                            cancel = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "This is the human reason, not the machine result. Leave it blank to keep it explicitly unrecorded; Seshat will not invent one.",
                        )
                        .size(11.5)
                        .color(visuals.weak_text_color()),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.add(
                    TextEdit::multiline(&mut draft)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("Saved because it named the failure mode I was looking for..."),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if update_primary_button(ui, "Save reason", self.dark).clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if save {
            if self
                .manifests
                .set_human_reason(&channel_id, &post_id, &draft)
            {
                self.watch_view_cache = None;
                self.notify("Custody reason saved.");
            } else {
                self.notify("Could not update the custody record for that post.");
            }
        } else if !cancel {
            self.reason_edit = Some((post_id, channel_id, draft));
        }
    }

    fn delete_channel_modal(&mut self, ctx: &egui::Context) {
        let Some(id) = self.delete_channel.clone() else {
            return;
        };
        let name = self
            .catalog
            .channels
            .iter()
            .find(|channel| channel.id == id)
            .map(|channel| channel.name.clone())
            .unwrap_or_else(|| id.clone());
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let mut cancelling = false;
        let mut confirming = false;

        egui::Modal::new(egui::Id::unique("seshat-delete-channel-modal"))
            .backdrop_color(Color32::from_black_alpha(200))
            .frame(
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(14.0)
                    .inner_margin(Margin::symmetric(22, 18))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    )),
            )
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.add(egui::Label::new(
                    RichText::new(format!("Delete {name}?")).size(20.0).strong(),
                ));
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Are you sure? this will delete all of this channel's files!",
                        )
                        .size(13.0),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "The folder {} and its cached artwork will be removed permanently.",
                            self.data_dir.join(&id).display()
                        ))
                        .size(11.0)
                        .color(visuals.weak_text_color()),
                    )
                    .wrap(),
                );
                ui.add_space(16.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Delete channel")
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(Color32::from_rgb(165, 48, 48))
                            .corner_radius(8.0)
                            .min_size(Vec2::new(120.0, 34.0)),
                        )
                        .clicked()
                    {
                        confirming = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancelling = true;
                    }
                });
            });

        if confirming {
            let affected = match &self.view {
                View::Channel(channel_id) => channel_id == &id,
                View::Watch(post_id) => self
                    .catalog
                    .post(post_id)
                    .map(|post| post.channel_id == id)
                    .unwrap_or(false),
                _ => false,
            };
            if affected {
                self.set_view(View::Home);
            }
            self.delete_channel = None;
            match self.remove_channel_files(&id) {
                Ok(()) => {
                    self.reload(false);
                    self.notify(format!("Deleted {name}."));
                }
                Err(error) => self.notify(error),
            }
        } else if cancelling {
            self.delete_channel = None;
        }
    }

    fn channel_settings_modal(&mut self, ctx: &egui::Context) {
        let Some(id) = self.channel_settings.clone() else {
            return;
        };
        let Some(channel) = self.catalog.channel(&id).cloned() else {
            self.channel_settings = None;
            return;
        };
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let visuals = ctx.style_of(theme).visuals.clone();
        let mut archival = self.archival_channels.contains(&id);
        let mut auto_update = self.auto_update_channels.contains(&id);
        let mut close = false;
        let mut open_channel_folder = false;
        let mut run_conversion = false;
        let mut install_ffmpeg = false;
        let mut open_ffmpeg = false;
        let mut delete = false;
        let channel_path = self.data_dir.join(&id);
        let streams = channel.stream_count;
        let archived = channel.archived_count;
        let conversion = self
            .convert_task
            .as_ref()
            .filter(|task| task.channel_id.as_deref() == Some(id.as_str()));
        let can_run = streams > 0
            && self.ffmpeg_exe.is_some()
            && self.convert_task.is_none()
            && self.update_task.is_none();
        let conversion_progress =
            conversion.map(|task| (task.progress, task.message.clone(), task.started));

        egui::Modal::new(egui::Id::unique("seshat-channel-settings-modal"))
            .backdrop_color(Color32::from_black_alpha(190))
            .frame(
                Frame::NONE
                    .fill(visuals.window_fill)
                    .corner_radius(16.0)
                    .inner_margin(Margin::symmetric(22, 18))
                    .stroke(Stroke::new(
                        1.0,
                        visuals.widgets.noninteractive.bg_stroke.color,
                    )),
            )
            .show(ctx, |ui| {
                ui.set_width(540.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(
                            RichText::new("Channel settings").size(22.0).strong(),
                        ));
                        ui.add(egui::Label::new(
                            RichText::new(&channel.name)
                                .size(12.0)
                                .color(visuals.weak_text_color()),
                        ));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if modal_close_button(ui).on_hover_text("Close").clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(12.0);
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{} archival",
                        self.archive_format.target_label()
                    ))
                    .size(14.0)
                    .strong(),
                ));
                ui.add_space(4.0);
                ui.checkbox(
                    &mut archival,
                    format!(
                        "Enable {} archival for this channel",
                        self.archive_format.target_label()
                    ),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Converts temporary HLS streams to {}, embeds available subtitles, and removes the temporary playlist after each successful conversion.",
                            self.archive_format.target_label()
                        ))
                        .size(11.0)
                        .color(visuals.weak_text_color()),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{streams} temporary {} · {archived} archived video {}",
                            if streams == 1 { "stream" } else { "streams" },
                            if archived == 1 { "file" } else { "files" }
                        ))
                        .size(11.0)
                        .color(visuals.weak_text_color()),
                    ),
                );
                ui.add_space(5.0);
                if let Some(path) = &self.ffmpeg_exe {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            Color32::from_rgb(105, 196, 128),
                            RichText::new("●").size(12.0),
                        );
                        ui.add(egui::Label::new(
                            RichText::new("FFmpeg ready").size(11.5),
                        ));
                        ui.add(
                            egui::Label::new(
                                RichText::new(path.display().to_string())
                                    .monospace()
                                    .size(9.5)
                                    .color(visuals.weak_text_color()),
                            )
                            .truncate(),
                        );
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            Color32::from_rgb(226, 112, 112),
                            RichText::new("FFmpeg is required.").size(11.5),
                        );
                        if ui.button("Install FFmpeg").clicked() {
                            install_ffmpeg = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "FFmpeg by the FFmpeg team · Windows builds by BtbN",
                                )
                                .size(10.0)
                                .color(visuals.weak_text_color()),
                            )
                            .wrap(),
                        );
                        ui.hyperlink_to("ffmpeg.org", downloader::FFMPEG_SITE);
                        if ui.link("source").clicked() {
                            open_ffmpeg = true;
                        }
                    });
                }
                ui.add_space(8.0);
                let (fill, text_color) = if self.dark {
                    (Color32::WHITE, Color32::BLACK)
                } else {
                    (Color32::from_rgb(24, 24, 24), Color32::WHITE)
                };
                let button = egui::Button::new(
                    RichText::new(if conversion.is_some() {
                        "Archiving..."
                    } else {
                        "Run archival conversion now"
                    })
                    .size(12.0)
                    .strong()
                    .color(text_color),
                )
                .fill(fill)
                .corner_radius(8.0)
                .min_size(Vec2::new(210.0, 34.0));
                if ui.add_enabled(can_run, button).clicked() {
                    run_conversion = true;
                }
                if let Some((progress, message, started)) = conversion_progress {
                    ui.add_space(6.0);
                    let eta = format_eta(progress, started);
                    thin_progress_bar(ui, progress, &message, eta.as_deref());
                }
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(12.0);
                ui.add(egui::Label::new(
                    RichText::new("Auto-update").size(14.0).strong(),
                ));
                ui.add_space(4.0);
                ui.add_enabled_ui(!channel.patreon_url.trim().is_empty(), |ui| {
                    ui.checkbox(
                        &mut auto_update,
                        "Check for new releases on launch and refresh",
                    );
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Runs PatreonDownloader for this creator, then runs {} archival if it is enabled. Existing archived videos are skipped so their temporary HLS files are not downloaded again.",
                            self.archive_format.target_label()
                        ))
                        .size(11.0)
                        .color(visuals.weak_text_color()),
                    )
                    .wrap(),
                );
                if channel.patreon_url.trim().is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "This channel has no Patreon URL in its metadata, so auto-update is unavailable.",
                            )
                            .size(10.5)
                            .color(Color32::from_rgb(226, 112, 112)),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&channel.patreon_url)
                                .monospace()
                                .size(9.5)
                                .color(visuals.weak_text_color()),
                        )
                        .truncate(),
                    );
                }
                if self.downloader_exe.is_none() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "PatreonDownloader is not installed, so auto-update will not run until it is added from the Download modal.",
                            )
                            .size(10.5)
                            .color(Color32::from_rgb(226, 112, 112)),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Open channel folder").clicked() {
                        open_channel_folder = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Delete channel")
                                        .size(11.5)
                                        .color(Color32::from_rgb(238, 120, 120)),
                                )
                                .fill(Color32::from_rgba_unmultiplied(120, 35, 35, 60))
                                .corner_radius(8.0),
                            )
                            .clicked()
                        {
                            delete = true;
                        }
                    });
                });
            });

        if archival != self.archival_channels.contains(&id) {
            if archival {
                self.archival_channels.insert(id.clone());
            } else {
                self.archival_channels.remove(&id);
            }
            self.persist_settings();
        }
        if auto_update != self.auto_update_channels.contains(&id) {
            if auto_update {
                self.auto_update_channels.insert(id.clone());
            } else {
                self.auto_update_channels.remove(&id);
            }
            self.persist_settings();
        }
        if open_channel_folder {
            open_folder(&channel_path);
        }
        if install_ffmpeg && self.install_task.is_none() {
            self.install_task = Some(InstallTask {
                tool: downloader::Tool::Ffmpeg,
                receiver: downloader::start_install(downloader::Tool::Ffmpeg),
                started: Instant::now(),
                progress: 0.0,
                message: "Starting...".to_owned(),
            });
        }
        if run_conversion {
            if let Some(ffmpeg) = self.ffmpeg_exe.clone() {
                let conversion_url = channel_posts_url(&channel.patreon_url);
                let ledger_id = self.ledger.start(&conversion_url, true);
                self.convert_task = Some(ConvertTask {
                    receiver: downloader::start_channel_conversion(
                        channel_path.clone(),
                        ffmpeg,
                        self.archive_format,
                    ),
                    progress: 0.0,
                    message: "Preparing conversion...".to_owned(),
                    started: Instant::now(),
                    since_epoch: manifest::now_epoch(),
                    channel_id: Some(id.clone()),
                    channel_name: Some(channel.name.clone()),
                    ledger_id,
                    url: conversion_url,
                });
            }
        }
        if open_ffmpeg {
            ctx.open_url(OpenUrl::new_tab(downloader::FFMPEG_REPO));
        }
        if delete {
            self.channel_settings = None;
            self.delete_channel = Some(id);
        } else if close {
            self.channel_settings = None;
        }
    }

    fn remove_channel_files(&self, id: &str) -> Result<(), String> {
        if id.is_empty() || id == "." || id == ".." || id.contains('/') || id.contains('\\') {
            return Err("That channel folder name is not safe to delete.".to_owned());
        }
        let folder = self.data_dir.join(id);
        if folder.exists() {
            fs::remove_dir_all(&folder)
                .map_err(|error| format!("Could not delete {}: {error}", folder.display()))?;
        }
        let post_ids: Vec<String> = self
            .catalog
            .posts
            .iter()
            .filter(|post| post.channel_id == id)
            .map(|post| post.id.clone())
            .collect();
        if let Ok(entries) = fs::read_dir(&self.cache_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let belongs = post_ids.iter().any(|post_id| {
                    name.ends_with(&format!("_{post_id}.jpg"))
                        || name.contains(&format!("{post_id}_"))
                });
                if belongs {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let watch_later = self.cache_dir.join("watch-later");
        if let Ok(entries) = fs::read_dir(&watch_later) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if post_ids.iter().any(|post_id| name.contains(post_id)) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(())
    }

    fn header_inner(&mut self, ui: &mut Ui) {
        let mut next_view = None;
        let mut open_settings = false;
        let mut open_download = false;
        let mut refresh_requested = false;

        let row_height = 42.0;
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), row_height), Sense::hover());

        let brand_rect = Rect::from_min_size(row_rect.min, Vec2::new(220.0, row_height));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(brand_rect)
                .layout(Layout::left_to_right(Align::Center))
                .id_salt("header-brand"),
            |ui| {
                let (logo_rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(logo_rect, 9.0, Color32::from_rgb(13, 13, 13));
                painter.rect_stroke(
                    logo_rect.shrink(0.5),
                    9.0,
                    Stroke::new(1.0, Color32::from_white_alpha(22)),
                    StrokeKind::Inside,
                );
                self.draw_logo_star(ui, logo_rect.shrink(6.0));

                ui.add_space(1.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(
                        RichText::new("Seshat").size(22.0).strong(),
                    ));
                    ui.add(egui::Label::new(
                        RichText::new("ARCHIVE")
                            .size(9.0)
                            .strong()
                            .color(ui.visuals().weak_text_color()),
                    ));
                });
            },
        );

        let search_width = (row_rect.width() * 0.42).clamp(280.0, 620.0);
        let search_rect = Rect::from_center_size(
            Pos2::new(row_rect.center().x, row_rect.center().y),
            Vec2::new(search_width, 34.0),
        );
        let accent = ui.visuals().hyperlink_color;
        let search_bg = ui.visuals().extreme_bg_color;
        ui.painter().rect_filled(search_rect, 9.0, search_bg);

        let search = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(search_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::TopDown))
                    .id_salt("header-search"),
                |ui| {
                    ui.add_sized(
                        [search_width, 34.0],
                        TextEdit::singleline(&mut self.search)
                            .hint_text("Search the archive")
                            .desired_width(search_width)
                            .frame(Frame::NONE.inner_margin(Margin {
                                left: 34,
                                right: 12,
                                top: 8,
                                bottom: 8,
                            }))
                            .align(Align2::LEFT_CENTER),
                    )
                },
            )
            .inner;

        let (search_tint, search_stroke_width) = if search.has_focus() {
            (accent, 1.4)
        } else {
            (ui.visuals().weak_text_color(), 1.0)
        };
        let painter = ui.painter();
        painter.rect_stroke(
            search_rect,
            9.0,
            Stroke::new(search_stroke_width, search_tint),
            StrokeKind::Inside,
        );
        let icon_center = Pos2::new(search_rect.left() + 17.0, search_rect.center().y);
        painter.circle_stroke(
            icon_center,
            5.0,
            Stroke::new(search_stroke_width, search_tint),
        );
        painter.line_segment(
            [
                icon_center + Vec2::new(3.6, 3.6),
                icon_center + Vec2::new(8.5, 8.5),
            ],
            Stroke::new(search_stroke_width, search_tint),
        );

        if search.changed() {
            self.search_tokens = self
                .search
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            if !matches!(
                self.view,
                View::Home | View::Channel(_) | View::Bookmarks | View::History
            ) {
                next_view = Some(View::Home);
            }
        }

        let refresh_rect = Rect::from_center_size(
            Pos2::new(row_rect.right() - 60.0, row_rect.center().y),
            Vec2::new(34.0, 34.0),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(refresh_rect)
                .layout(Layout::centered_and_justified(egui::Direction::TopDown))
                .id_salt("header-refresh"),
            |ui| {
                if refresh_button(ui)
                    .on_hover_text("Refresh and check for new releases")
                    .clicked()
                {
                    refresh_requested = true;
                }
            },
        );

        let settings_rect = Rect::from_center_size(
            Pos2::new(row_rect.right() - 20.0, row_rect.center().y),
            Vec2::new(34.0, 34.0),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(settings_rect)
                .layout(Layout::centered_and_justified(egui::Direction::TopDown))
                .id_salt("header-settings"),
            |ui| {
                if settings_button(ui).on_hover_text("Settings").clicked() {
                    open_settings = true;
                }
            },
        );

        ui.add_space(5.0);
        let current_view = self.view.clone();
        let active_channel = self.active_channel_id();
        ScrollArea::horizontal()
            .id_salt("channel-tabs")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if nav_tab(ui, "Home", current_view == View::Home, None).clicked() {
                        next_view = Some(View::Home);
                    }
                    if nav_tab(ui, "Channels", current_view == View::Channels, None).clicked() {
                        next_view = Some(View::Channels);
                    }
                    if nav_tab(ui, "Bookmarks", current_view == View::Bookmarks, None).clicked() {
                        next_view = Some(View::Bookmarks);
                    }
                    if nav_tab(ui, "History", current_view == View::History, None).clicked() {
                        next_view = Some(View::History);
                    }
                    if !self.catalog.channels.is_empty() {
                        ui.add_space(4.0);
                        ui.add(egui::Separator::default().vertical());
                    }
                    for channel in &self.catalog.channels {
                        let selected = active_channel.as_deref() == Some(channel.id.as_str());
                        if nav_tab(ui, &channel.name, selected, channel.avatar.as_ref()).clicked() {
                            next_view = Some(View::Channel(channel.id.clone()));
                        }
                    }
                    ui.add_space(2.0);
                    if plus_button(ui)
                        .on_hover_text("Add a channel from Patreon")
                        .clicked()
                    {
                        open_download = true;
                    }
                });
            });

        if let Some(view) = next_view {
            self.set_view(view);
        }
        if open_settings {
            self.settings_open = true;
        }
        if open_download {
            self.download_open = true;
            self.download_scroll_reset = true;
            self.downloader_exe = downloader::find_downloader();
            self.ffmpeg_exe = downloader::find_ffmpeg();
        }
        if refresh_requested {
            self.reload(true);
            self.enqueue_auto_updates(true);
        }
    }

    fn home(&mut self, ui: &mut Ui) {
        if self.search.is_empty() {
            self.archive_hero(ui);
            self.attention_panel(ui);
            self.continue_watching(ui);
        }

        self.ensure_filter_cache(None);
        let count = self.filtered_count(None);
        self.toolbar(ui, "Latest", count);
        self.ensure_filter_cache(None);
        let posts = self.filtered_posts(None);
        let mut open = None;
        let mut bookmark = None;
        self.render_grid(ui, &posts, &mut open, &mut bookmark);
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        if let Some(id) = bookmark {
            self.toggle_bookmark(&id);
        }
        self.footer(ui);
    }

    fn attention_panel(&mut self, ui: &mut Ui) {
        let failures = self.ledger.attention();
        if failures.is_empty() {
            return;
        }
        let mut retry: Option<(String, bool, String)> = None;
        let mut dismiss: Option<String> = None;
        let mut open_health = false;

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new("Needs attention").size(18.0).strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Open Health").clicked() {
                    open_health = true;
                }
                ui.add(egui::Label::new(
                    RichText::new(format!("{} failed", failures.len()))
                        .size(10.5)
                        .color(ui.visuals().weak_text_color()),
                ));
            });
        });
        ui.add(egui::Label::new(
            RichText::new(
                "These attempts did not produce a verified artifact. Retry, or dismiss them once handled.",
            )
            .size(11.5)
            .color(ui.visuals().weak_text_color()),
        ).wrap());
        ui.add_space(7.0);
        for entry in failures.iter().take(2) {
            let attempts = self.ledger.attempts_for_url(&entry.url);
            Frame::NONE
                .fill(ui.visuals().widgets.inactive.bg_fill)
                .corner_radius(10.0)
                .inner_margin(Margin::symmetric(13, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(
                            RichText::new(entry.status.label())
                                .size(11.0)
                                .strong()
                                .color(Color32::from_rgb(226, 112, 112)),
                        ));
                        ui.add(
                            egui::Label::new(
                                RichText::new(truncate(&entry.url, 96))
                                    .size(11.0)
                                    .color(ui.visuals().weak_text_color()),
                            )
                            .truncate(),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{} | {} attempt{}",
                                &entry.message,
                                attempts,
                                if attempts == 1 { "" } else { "s" }
                            ))
                            .size(11.0)
                            .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Retry").clicked() {
                            retry = Some((entry.url.clone(), entry.convert, entry.id.clone()));
                        }
                        if ui.button("Dismiss").clicked() {
                            dismiss = Some(entry.url.clone());
                        }
                    });
                });
            ui.add_space(6.0);
        }
        if failures.len() > 2 {
            ui.add(egui::Label::new(
                RichText::new(format!(
                    "...and {} more. Open Health for the full ledger.",
                    failures.len() - 2
                ))
                .size(10.5)
                .color(ui.visuals().weak_text_color()),
            ));
        }

        if let Some((url, convert, cause)) = retry {
            self.begin_download_caused(&url, convert, Some(&cause));
        }
        if let Some(url) = dismiss {
            self.ledger.dismiss(&url);
            self.notify("Removed from the attention queue.");
        }
        if open_health {
            self.settings_tab = SettingsTab::Health;
            self.settings_open = true;
        }
    }

    fn continue_watching(&mut self, ui: &mut Ui) {
        let ids = self.watch_state.continue_watching_ids();
        let posts = ids
            .iter()
            .filter_map(|id| self.catalog.post(id))
            .filter(|post| post.has_video())
            .collect::<Vec<_>>();
        if posts.is_empty() {
            return;
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new("Continue watching").size(18.0).strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!("{} in progress", posts.len()))
                        .size(10.5)
                        .color(ui.visuals().weak_text_color()),
                ));
            });
        });
        ui.add_space(7.0);
        let mut open = None;
        let mut remove = None;
        ScrollArea::horizontal()
            .id_salt("continue-watching")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for post in &posts {
                        let channel = self.catalog.channel_for_post(post);
                        let action = side_card(
                            ui,
                            post,
                            channel,
                            360.0,
                            self.watch_state.progress(&post.id),
                            true,
                        );
                        if action.open {
                            open = Some(post.id.clone());
                        }
                        if action.remove {
                            remove = Some(post.id.clone());
                        }
                        ui.add_space(8.0);
                    }
                });
            });
        if let Some(id) = remove {
            self.watch_state.dismiss_continue(&id);
            self.watch_state.save();
            self.notify("Removed from Continue watching.");
        }
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        ui.add_space(6.0);
    }

    fn archive_hero(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let height = 214.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 16.0, Color32::from_rgb(16, 16, 16));
        painter.circle_filled(
            Pos2::new(rect.right() - 110.0, rect.top() + 20.0),
            170.0,
            Color32::from_white_alpha(18),
        );
        painter.circle_filled(
            Pos2::new(rect.left() + 50.0, rect.bottom() + 30.0),
            140.0,
            Color32::from_white_alpha(8),
        );
        painter.rect_stroke(
            rect,
            16.0,
            Stroke::new(1.0, Color32::from_white_alpha(18)),
            StrokeKind::Inside,
        );

        let logo_center = Pos2::new(rect.left() + 88.0, rect.center().y - 4.0);
        self.draw_logo_full(
            ui,
            Rect::from_center_size(logo_center, Vec2::new(130.0, 195.0)),
        );

        let text_x = rect.left() + 166.0;
        painter.text(
            Pos2::new(text_x, rect.top() + 57.0),
            Align2::LEFT_TOP,
            "Seshat Archive",
            FontId::proportional(38.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(text_x, rect.top() + 106.0),
            Align2::LEFT_TOP,
            "Every downloaded channel, episode, and post — in one place.",
            FontId::proportional(14.0),
            Color32::from_white_alpha(196),
        );

        let video_count = self
            .catalog
            .channels
            .iter()
            .map(|channel| channel.video_count)
            .sum::<usize>();
        let mut chip_x = text_x;
        for label in [
            format!(
                "{} {}",
                self.catalog.channels.len(),
                if self.catalog.channels.len() == 1 {
                    "channel"
                } else {
                    "channels"
                }
            ),
            format!("{video_count} videos"),
            format!("{} posts", self.catalog.posts.len()),
        ] {
            chip_x += paint_pill(&painter, Pos2::new(chip_x, rect.top() + 139.0), &label) + 7.0;
        }

        if width > 860.0 {
            let button_rect = Rect::from_min_size(
                Pos2::new(rect.right() - 198.0, rect.center().y - 21.0),
                Vec2::new(174.0, 42.0),
            );
            let button = egui::Button::new(
                RichText::new("Browse channels")
                    .strong()
                    .color(Color32::BLACK),
            )
            .fill(Color32::WHITE)
            .corner_radius(21.0)
            .min_size(Vec2::new(174.0, 42.0));
            if ui.place(button_rect, button).clicked() {
                self.set_view(View::Channels);
            }
        }
    }

    fn channel_view(&mut self, ui: &mut Ui, channel_id: &str) {
        let Some(channel) = self.catalog.channel(channel_id).cloned() else {
            ui.label("That channel is no longer in the archive.");
            return;
        };

        self.channel_hero(ui, &channel);
        self.ensure_filter_cache(Some(channel_id));
        let count = self.filtered_count(Some(channel_id));
        self.toolbar(ui, "Latest from this channel", count);
        self.ensure_filter_cache(Some(channel_id));
        let posts = self.filtered_posts(Some(channel_id));
        let mut open = None;
        let mut bookmark = None;
        self.render_grid(ui, &posts, &mut open, &mut bookmark);
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        if let Some(id) = bookmark {
            self.toggle_bookmark(&id);
        }
        self.footer(ui);
    }

    fn bookmarks_view(&mut self, ui: &mut Ui) {
        let ids = self.watch_state.bookmark_ids();
        let total = ids
            .iter()
            .filter(|id| self.catalog.post(id).is_some_and(|post| post.has_video()))
            .count();
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new("Saved videos").size(24.0).strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{total} {}",
                        if total == 1 { "video" } else { "videos" }
                    ))
                    .size(11.5)
                    .color(ui.visuals().weak_text_color()),
                ));
            });
        });
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Videos you save for later. Bookmark from any video card or watch page.",
                )
                .size(11.5)
                .color(ui.visuals().weak_text_color()),
            )
            .wrap(),
        );
        ui.add_space(12.0);

        let posts = ids
            .iter()
            .filter_map(|id| self.catalog.post(id))
            .filter(|post| post.has_video() && self.matches_search(post))
            .collect::<Vec<_>>();
        if posts.is_empty() {
            self.empty_collection(
                ui,
                if self.search.is_empty() {
                    "No saved videos yet"
                } else {
                    "Nothing matches your search"
                },
                if self.search.is_empty() {
                    "Use the bookmark button on a video to keep it here."
                } else {
                    "Try a different search or clear the search field."
                },
            );
            return;
        }

        let mut open = None;
        let mut bookmark = None;
        self.render_grid(ui, &posts, &mut open, &mut bookmark);
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        if let Some(id) = bookmark {
            self.toggle_bookmark(&id);
        }
        self.footer(ui);
    }

    fn history_view(&mut self, ui: &mut Ui) {
        let ids = self.watch_state.history_ids();
        let total = ids
            .iter()
            .filter(|id| self.catalog.post(id).is_some_and(|post| post.has_video()))
            .count();
        let mut clear = false;
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new("Watch history").size(24.0).strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{total} {}",
                        if total == 1 { "video" } else { "videos" }
                    ))
                    .size(11.5)
                    .color(ui.visuals().weak_text_color()),
                ));
                if total > 0 && ui.button("Clear history").clicked() {
                    clear = true;
                }
            });
        });
        ui.add(
            egui::Label::new(
                RichText::new("Videos you have opened, newest first, with their watch progress.")
                    .size(11.5)
                    .color(ui.visuals().weak_text_color()),
            )
            .wrap(),
        );
        ui.add_space(12.0);

        if clear {
            self.watch_state.clear_history();
            self.watch_state.save();
            self.notify("Watch history cleared.");
            return;
        }

        let posts = ids
            .iter()
            .filter_map(|id| self.catalog.post(id))
            .filter(|post| post.has_video() && self.matches_search(post))
            .collect::<Vec<_>>();
        if posts.is_empty() {
            self.empty_collection(
                ui,
                if self.search.is_empty() {
                    "No watch history yet"
                } else {
                    "Nothing matches your search"
                },
                if self.search.is_empty() {
                    "Videos you open will appear here."
                } else {
                    "Try a different search or clear the search field."
                },
            );
            return;
        }

        let mut open = None;
        let mut bookmark = None;
        self.render_grid(ui, &posts, &mut open, &mut bookmark);
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        if let Some(id) = bookmark {
            self.toggle_bookmark(&id);
        }
        self.footer(ui);
    }

    fn empty_collection(&self, ui: &mut Ui, title: &str, body: &str) {
        Frame::NONE
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(14.0)
            .inner_margin(Margin::symmetric(24, 60))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add(egui::Label::new(RichText::new(title).size(18.0).strong()));
                    ui.add(egui::Label::new(
                        RichText::new(body).color(ui.visuals().weak_text_color()),
                    ));
                });
            });
    }

    fn channel_hero(&mut self, ui: &mut Ui, channel: &Channel) {
        let width = ui.available_width();
        let height = 200.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 16.0, Color32::from_rgb(20, 20, 20));
        if channel.banner.is_some() {
            paint_banner(ui, rect, channel, 16.0);
            painter.rect_filled(rect, 16.0, Color32::from_black_alpha(130));
        } else {
            painter.circle_filled(
                Pos2::new(rect.right() - 130.0, rect.top() + 16.0),
                180.0,
                Color32::from_white_alpha(16),
            );
        }
        painter.rect_stroke(
            rect,
            16.0,
            Stroke::new(1.0, Color32::from_white_alpha(20)),
            StrokeKind::Inside,
        );

        let avatar_rect = Rect::from_center_size(
            Pos2::new(rect.left() + 78.0, rect.center().y),
            Vec2::new(86.0, 86.0),
        );
        paint_avatar(ui, avatar_rect, channel);

        let text_x = rect.left() + 146.0;
        ui.painter().text(
            Pos2::new(text_x, rect.top() + 48.0),
            Align2::LEFT_TOP,
            &channel.name,
            FontId::proportional(34.0),
            Color32::WHITE,
        );
        ui.painter().text(
            Pos2::new(text_x, rect.top() + 92.0),
            Align2::LEFT_TOP,
            &channel.tagline,
            FontId::proportional(14.0),
            Color32::from_white_alpha(196),
        );

        let mut chip_x = text_x;
        for label in [
            format!("{} videos", channel.video_count),
            format!("{} posts", channel.post_count),
            format!("{} patrons", format_count(channel.patron_count)),
        ] {
            chip_x += paint_pill(&painter, Pos2::new(chip_x, rect.top() + 119.0), &label) + 7.0;
        }

        if let Some(latest) = self
            .catalog
            .posts
            .iter()
            .find(|post| post.channel_id == channel.id && post.has_video())
            .cloned()
        {
            if width > 800.0 {
                let button_rect = Rect::from_min_size(
                    Pos2::new(rect.right() - 178.0, rect.center().y - 21.0),
                    Vec2::new(154.0, 42.0),
                );
                let button =
                    egui::Button::new(RichText::new("Play latest").strong().color(Color32::BLACK))
                        .fill(Color32::WHITE)
                        .corner_radius(21.0)
                        .min_size(Vec2::new(154.0, 42.0));
                if ui.place(button_rect, button).clicked() {
                    self.play_post(&latest.id);
                }
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, section: &str, count: usize) {
        ui.add_space(12.0);
        let scope_channel = match &self.view {
            View::Channel(id) => Some(id.clone()),
            _ => None,
        };
        let mut filters = Filter::fixed().into_iter().collect::<Vec<_>>();
        for category in self.categories_for(scope_channel.as_deref()) {
            filters.push(Filter::Category(category));
        }
        if !filters.contains(&self.filter) {
            self.filter = Filter::All;
        }

        ui.horizontal(|ui| {
            for filter in filters {
                if filter_chip(ui, filter.label(), self.filter == filter).clicked() {
                    self.filter = filter;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(self.sort.label())
                    .show_ui(ui, |ui| {
                        for sort in Sort::ALL {
                            ui.selectable_value(&mut self.sort, sort, sort.label());
                        }
                    });
            });
        });
        ui.add_space(9.0);
        let images = self.filter == Filter::Images;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new(if images { "Images" } else { section })
                    .size(20.0)
                    .strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{count} {}",
                        if images {
                            if count == 1 { "image" } else { "images" }
                        } else if count == 1 {
                            "post"
                        } else {
                            "posts"
                        }
                    ))
                    .size(12.0)
                    .color(ui.visuals().weak_text_color()),
                ));
            });
        });
        ui.add_space(7.0);
    }

    fn render_grid(
        &self,
        ui: &mut Ui,
        posts: &[&Post],
        open: &mut Option<String>,
        bookmark: &mut Option<String>,
    ) {
        if posts.is_empty() {
            Frame::NONE
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(14.0)
                .inner_margin(Margin::symmetric(24, 60))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(
                            RichText::new("No posts found").size(18.0).strong(),
                        ));
                        ui.add(egui::Label::new(
                            RichText::new(if self.search.is_empty() {
                                "There are no posts in this filter."
                            } else {
                                "Nothing matches your search."
                            })
                            .color(ui.visuals().weak_text_color()),
                        ));
                    });
                });
            return;
        }

        if self.filter == Filter::Images && posts.iter().all(|post| post.kind == PostKind::Image) {
            self.render_image_gallery(ui, posts, open);
            return;
        }

        let width = ui.available_width();
        let min_card = 290.0;
        let gap = 16.0;
        let columns = (((width + gap) / (min_card + gap)).floor() as usize).clamp(1, 4);
        let card_width = ((width - gap * (columns.saturating_sub(1)) as f32) / columns as f32)
            .floor()
            .max(220.0);

        let image_height = (card_width * 9.0 / 16.0).round();
        let row_height = image_height + 67.0;
        let row_gap = 18.0;
        let row_stride = row_height + row_gap;
        let rows = posts.len().div_ceil(columns);
        let clip = ui.clip_rect();
        let grid_top = ui.cursor().top();
        let (first_row, last_row) = if rows <= 6 || clip.height() <= 1.0 {
            (0, rows)
        } else {
            let first = ((clip.top() - grid_top) / row_stride).floor().max(0.0) as usize;
            let first = first.min(rows);
            let last = ((((clip.bottom() - grid_top) / row_stride).ceil() as usize) + 1)
                .min(rows)
                .max(first);
            (first, last)
        };

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if first_row > 0 {
                ui.add_space(first_row as f32 * row_stride);
            }
            for row in first_row..last_row {
                ui.allocate_ui_with_layout(
                    Vec2::new(width, row_height),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.x = gap;
                        let start = row * columns;
                        let end = (start + columns).min(posts.len());
                        for post in &posts[start..end] {
                            let channel = self.catalog.channel_for_post(post);
                            let action = post_card(
                                ui,
                                post,
                                channel,
                                card_width,
                                self.watch_state.progress(&post.id),
                                self.watch_state.is_bookmarked(&post.id),
                            );
                            if action.open {
                                *open = Some(post.id.clone());
                            }
                            if action.bookmark {
                                *bookmark = Some(post.id.clone());
                            }
                        }
                    },
                );
                ui.add_space(row_gap);
            }
            let remaining = rows.saturating_sub(last_row);
            if remaining > 0 {
                ui.add_space(remaining as f32 * row_stride);
            }
        });
    }

    fn render_image_gallery(&self, ui: &mut Ui, posts: &[&Post], open: &mut Option<String>) {
        let width = ui.available_width();
        let gap = 12.0;
        let min_column = 240.0;
        let columns = (((width + gap) / (min_column + gap)).floor() as usize).clamp(2, 4);
        let column_width =
            ((width - gap * columns.saturating_sub(1) as f32) / columns as f32).max(180.0);
        let origin = ui.cursor().min;
        let mut heights = vec![0.0f32; columns];
        let mut tiles = Vec::with_capacity(posts.len());
        for post in posts {
            let column = heights
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(index, _)| index)
                .unwrap_or(0);
            let aspect = if post.width > 0 && post.height > 0 {
                post.width as f32 / post.height as f32
            } else {
                4.0 / 3.0
            }
            .clamp(0.55, 2.4);
            let tile_height = (column_width / aspect).round().max(120.0);
            let position = Pos2::new(
                origin.x + column as f32 * (column_width + gap),
                origin.y + heights[column],
            );
            tiles.push((
                *post,
                Rect::from_min_size(position, Vec2::new(column_width, tile_height)),
            ));
            heights[column] += tile_height + gap;
        }
        let total_height = (heights.iter().copied().fold(0.0f32, f32::max) - gap).max(1.0);
        let _ = ui.allocate_exact_size(Vec2::new(width, total_height), Sense::hover());
        let clip = ui.clip_rect();
        for (post, tile) in tiles {
            if tile.bottom() < clip.top() || tile.top() > clip.bottom() {
                continue;
            }
            let response = ui.interact(
                tile,
                ui.scope_id().with(("gallery", post.id.as_str())),
                Sense::click(),
            );
            let source = post
                .gallery
                .as_ref()
                .or(post.image.as_ref())
                .or(post.thumb.as_ref());
            if let Some(source) = source {
                paint_image(ui, tile, source, 10.0);
            } else {
                ui.painter()
                    .rect_filled(tile, 10.0, fallback_color(&post.id));
            }
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                ui.painter().rect_stroke(
                    tile,
                    10.0,
                    Stroke::new(1.5, ui.visuals().hyperlink_color),
                    StrokeKind::Inside,
                );
                let caption = Rect::from_min_max(
                    Pos2::new(tile.left() + 8.0, tile.bottom() - 38.0),
                    Pos2::new(tile.right() - 8.0, tile.bottom() - 8.0),
                );
                ui.painter()
                    .rect_filled(caption, 7.0, Color32::from_black_alpha(165));
                ui.painter().text(
                    Pos2::new(caption.left() + 8.0, caption.center().y),
                    Align2::LEFT_CENTER,
                    truncate(&post.title, 34),
                    FontId::proportional(11.5),
                    Color32::WHITE,
                );
            }
            if response.clicked() {
                *open = Some(post.id.clone());
            }
        }
    }

    fn channels_view(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let mut rescan = false;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new("Channels").size(34.0).strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Rescan folders").clicked() {
                    rescan = true;
                }
            });
        });
        ui.add_space(12.0);

        if self.catalog.channels.is_empty() {
            Frame::NONE
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(14.0)
                .inner_margin(Margin::symmetric(24, 55))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(
                            RichText::new("No channels yet").size(18.0).strong(),
                        ));
                        ui.add(egui::Label::new(
                            RichText::new(format!(
                                "Add an export folder with page_*.json files to {DEFAULT_DATA_DIR}, then rescan."
                            ))
                            .color(ui.visuals().weak_text_color()),
                        ));
                    });
                });
            self.footer(ui);
            if rescan {
                self.reload(true);
                self.enqueue_auto_updates(true);
            }
            return;
        }

        let width = ui.available_width();
        let min_card = 300.0;
        let gap = 18.0;
        let columns = (((width + gap) / (min_card + gap)).floor() as usize).clamp(1, 3);
        let card_width = ((width - gap * (columns.saturating_sub(1)) as f32) / columns as f32)
            .floor()
            .max(300.0);

        let channels = &self.catalog.channels;
        let mut next_view = None;
        egui::Grid::new("channel-grid")
            .num_columns(columns)
            .spacing([gap, 18.0])
            .show(ui, |ui| {
                for (index, channel) in channels.iter().enumerate() {
                    let latest = self
                        .catalog
                        .latest_for_channel(&channel.id, 4)
                        .collect::<Vec<_>>();
                    if channel_card(ui, channel, &latest, card_width) {
                        next_view = Some(View::Channel(channel.id.clone()));
                    }
                    if (index + 1) % columns == 0 {
                        ui.end_row();
                    }
                }
            });

        self.footer(ui);
        if let Some(view) = next_view {
            self.set_view(view);
        }
        if rescan {
            self.reload(true);
            self.enqueue_auto_updates(true);
        }
    }

    fn image_view(&mut self, ui: &mut Ui, post: &Post, channel: Option<&Channel>) {
        let mut next_view = None;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if let Some(channel) = channel {
                if ui.link(RichText::new(&channel.name).size(12.0)).clicked() {
                    next_view = Some(View::Channel(channel.id.clone()));
                }
                ui.add(egui::Label::new(
                    RichText::new("/")
                        .size(12.0)
                        .color(ui.visuals().weak_text_color()),
                ));
            }
            ui.add(egui::Label::new(
                RichText::new("Image")
                    .size(12.0)
                    .color(ui.visuals().weak_text_color()),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(date_label(&post.published_at))
                        .size(11.5)
                        .color(ui.visuals().weak_text_color()),
                ));
            });
        });
        ui.add_space(10.0);

        let width = ui.available_width();
        let max_height = (ui.ctx().viewport_rect().height() - 270.0).clamp(300.0, 900.0);
        let (source_width, source_height) = if post.width > 0 && post.height > 0 {
            (post.width as f32, post.height as f32)
        } else {
            (4.0, 3.0)
        };
        let scale = (width / source_width).min(max_height / source_height);
        let image_size = Vec2::new(
            (source_width * scale).max(1.0),
            (source_height * scale).max(1.0),
        );
        let (stage, _) =
            ui.allocate_exact_size(Vec2::new(width, image_size.y.max(220.0)), Sense::hover());
        ui.painter()
            .rect_filled(stage, 16.0, Color32::from_rgb(10, 10, 10));
        let image_rect = Rect::from_center_size(stage.center(), image_size);
        if let Some(image) = post
            .image
            .as_ref()
            .or(post.gallery.as_ref())
            .or(post.thumb.as_ref())
        {
            paint_image(ui, image_rect, image, 12.0);
        } else {
            ui.painter()
                .rect_filled(image_rect, 12.0, fallback_color(&post.id));
        }

        ui.add_space(18.0);
        ui.add(egui::Label::new(
            RichText::new(&post.title).size(26.0).strong(),
        ));
        ui.add_space(9.0);
        ui.horizontal(|ui| {
            if let Some(channel) = channel {
                let (avatar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(38.0, 38.0), Sense::hover());
                paint_avatar(ui, avatar_rect, channel);
                ui.vertical(|ui| {
                    if ui
                        .link(RichText::new(&channel.name).size(14.0).strong())
                        .clicked()
                    {
                        next_view = Some(View::Channel(channel.id.clone()));
                    }
                    ui.add(egui::Label::new(
                        RichText::new(format!("{} patrons", format_count(channel.patron_count)))
                            .size(11.5)
                            .color(ui.visuals().weak_text_color()),
                    ));
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !post.patreon_url.is_empty() && ui.button("View on Patreon").clicked() {
                    ui.ctx()
                        .open_url(OpenUrl::new_tab(post.patreon_url.clone()));
                }
            });
        });

        if !post.description.is_empty() {
            ui.add_space(14.0);
            Frame::NONE
                .fill(ui.visuals().widgets.inactive.bg_fill)
                .corner_radius(12.0)
                .inner_margin(Margin::symmetric(18, 15))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if !post.episode_label.is_empty() {
                            chip(ui, &post.episode_label);
                        }
                        chip(ui, PostKind::Image.label());
                    });
                    ui.add_space(7.0);
                    ui.add(egui::Label::new(RichText::new(&post.description).size(14.0)).wrap());
                });
        }

        if let Some(view) = next_view {
            self.set_view(view);
        }
    }

    fn watch_view_data(&mut self, post_id: &str) -> Option<Arc<WatchViewData>> {
        if let Some(data) = self
            .watch_view_cache
            .as_ref()
            .filter(|data| data.post.id == post_id)
        {
            return Some(data.clone());
        }
        let post = self.catalog.post(post_id)?.clone();
        let channel = self.catalog.channel_for_post(&post).cloned();
        let provenance = self.manifests.post_record(&post.channel_id, &post.id);
        let up_next = if post.kind == PostKind::Image {
            Vec::new()
        } else {
            self.catalog
                .posts
                .iter()
                .filter(|item| {
                    item.channel_id == post.channel_id && item.has_video() && item.id != post.id
                })
                .take(12)
                .cloned()
                .collect()
        };
        let data = Arc::new(WatchViewData {
            post,
            channel,
            up_next,
            provenance,
        });
        self.watch_view_cache = Some(data.clone());
        Some(data)
    }

    fn watch_view(&mut self, ui: &mut Ui, post_id: &str) {
        let Some(data) = self.watch_view_data(post_id) else {
            ui.label("That post is no longer in the archive.");
            return;
        };
        let post = &data.post;
        let channel = data.channel.as_ref();
        if post.kind == PostKind::Image {
            self.image_view(ui, post, channel);
            return;
        }
        let up_next = &data.up_next;

        let width = ui.available_width();
        let stacked = width < 720.0;
        let side_width = (width * 0.27).clamp(300.0, 380.0);
        let main_width = if stacked {
            width
        } else {
            width - side_width - 18.0
        };
        let mut next_view = None;
        let mut play = false;
        let mut toggle_bookmark = false;
        let mut download_post = false;
        let mut edit_reason = false;

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(main_width, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_max_width(main_width);
                    if self.watch_media(ui, &post) {
                        play = true;
                    }
                    ui.add_space(12.0);
                    ui.add(egui::Label::new(
                        RichText::new(&post.title).size(24.0).strong(),
                    ));
                    ui.add_space(7.0);

                    ui.horizontal(|ui| {
                        if let Some(channel) = &channel {
                            let (avatar_rect, _) =
                                ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::hover());
                            paint_avatar(ui, avatar_rect, channel);
                        }
                        ui.vertical(|ui| {
                            if let Some(channel) = &channel {
                                if ui
                                    .link(RichText::new(&channel.name).size(15.0).strong())
                                    .clicked()
                                {
                                    next_view = Some(View::Channel(channel.id.clone()));
                                }
                                ui.add(egui::Label::new(
                                    RichText::new(format!(
                                        "{} patrons",
                                        format_count(channel.patron_count)
                                    ))
                                    .size(12.0)
                                    .color(ui.visuals().weak_text_color()),
                                ));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !post.patreon_url.is_empty()
                                && ui.button("View on Patreon").clicked()
                            {
                                ui.ctx()
                                    .open_url(OpenUrl::new_tab(post.patreon_url.clone()));
                            }
                            if post.kind == PostKind::Video {
                                let downloading = self
                                    .run_task
                                    .as_ref()
                                    .is_some_and(|task| task.url == post.patreon_url);
                                if downloading {
                                    ui.add(egui::Label::new(
                                        RichText::new("Downloading...")
                                            .size(11.5)
                                            .color(ui.visuals().weak_text_color()),
                                    ));
                                } else if post.has_archived_video() {
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Downloaded")
                                                .size(11.5)
                                                .strong()
                                                .color(Color32::from_rgb(105, 196, 128)),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("This video is already archived.");
                                } else if !post.patreon_url.is_empty() {
                                    let response = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Download").size(11.5).strong(),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Download this video to the archive.");
                                    if response.clicked() {
                                        download_post = true;
                                    }
                                }
                            }
                            if post.has_video()
                                && bookmark_button(ui, self.watch_state.is_bookmarked(&post.id))
                                    .clicked()
                            {
                                toggle_bookmark = true;
                            }
                        });
                    });

                    ui.add_space(12.0);
                    Frame::NONE
                        .fill(ui.visuals().widgets.inactive.bg_fill)
                        .corner_radius(12.0)
                        .inner_margin(Margin::symmetric(16, 13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(
                                    RichText::new(date_label(&post.published_at))
                                        .size(12.0)
                                        .color(ui.visuals().weak_text_color()),
                                ));
                                if !post.episode_label.is_empty() {
                                    chip(ui, &post.episode_label);
                                }
                                chip(ui, post.kind.label());
                            });
                            ui.add_space(6.0);
                            if post.description.is_empty() {
                                ui.add(egui::Label::new(
                                    RichText::new("No description for this post.")
                                        .color(ui.visuals().weak_text_color()),
                                ));
                            } else {
                                ui.add(
                                    egui::Label::new(RichText::new(&post.description).size(14.0))
                                        .wrap(),
                                );
                            }
                        });
                    ui.add_space(12.0);
                    match &data.provenance {
                        Some(record) => {
                            edit_reason = provenance_panel(ui, record);
                        }
                        None => {
                            ui.add(egui::Label::new(
                                RichText::new(
                                    "No custody record yet. Rescan the archive to build one.",
                                )
                                .size(11.0)
                                .color(ui.visuals().weak_text_color()),
                            ));
                        }
                    }
                },
            );

            if !stacked {
                ui.add_space(18.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(side_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(side_width);
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(
                                RichText::new("Up next").size(18.0).strong(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(channel) = &channel {
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "{} · {} videos",
                                            channel.name, channel.video_count
                                        ))
                                        .size(11.0)
                                        .color(ui.visuals().weak_text_color()),
                                    ));
                                }
                            });
                        });
                        ui.add_space(8.0);
                        for item in up_next {
                            let item_channel = self.catalog.channel_for_post(item);
                            let action = side_card(
                                ui,
                                item,
                                item_channel,
                                side_width,
                                self.watch_state.progress(&item.id),
                                false,
                            );
                            if action.open {
                                next_view = Some(View::Watch(item.id.clone()));
                            }
                            ui.add_space(7.0);
                        }
                    },
                );
            }
        });

        if stacked && !up_next.is_empty() {
            ui.add_space(18.0);
            ui.add(egui::Label::new(
                RichText::new("Up next").size(18.0).strong(),
            ));
            ui.add_space(8.0);
            for item in up_next {
                let item_channel = self.catalog.channel_for_post(item);
                let action = side_card(
                    ui,
                    item,
                    item_channel,
                    width,
                    self.watch_state.progress(&item.id),
                    false,
                );
                if action.open {
                    next_view = Some(View::Watch(item.id.clone()));
                }
                ui.add_space(7.0);
            }
        }

        if toggle_bookmark {
            self.toggle_bookmark(&post.id);
        }
        if download_post {
            if self.ffmpeg_exe.is_none() {
                self.notify(
                    "Install FFmpeg from the Download modal before downloading a video for the archive.",
                );
            } else {
                let url = post.patreon_url.clone();
                self.begin_download_caused(&url, true, None);
            }
        }
        if edit_reason {
            if let Some(record) = &data.provenance {
                let draft = if record.human_reason.is_empty() || record.human_reason == "unrecorded"
                {
                    String::new()
                } else {
                    record.human_reason.clone()
                };
                self.reason_edit = Some((post.id.clone(), post.channel_id.clone(), draft));
            }
        }
        if play {
            self.play_post(post_id);
        }
        if let Some(view) = next_view {
            self.set_view(view);
        }
    }

    fn watch_media(&mut self, ui: &mut Ui, post: &Post) -> bool {
        let width = ui.available_width();
        let height = (width * 9.0 / 16.0).round();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        let painter = ui.painter();
        painter.rect_filled(rect, 14.0, Color32::BLACK);

        if post.kind == PostKind::Video {
            let playing_here = self
                .embedded
                .as_ref()
                .map(|player| player.post_id() == post.id)
                .unwrap_or(false);
            if playing_here {
                let finished = self
                    .embedded
                    .as_ref()
                    .map(|player| player.is_finished())
                    .unwrap_or(true);
                if finished {
                    self.stop_video();
                    self.video_fullscreen = false;
                } else {
                    let frame = self.embedded.as_mut().and_then(|player| {
                        player.frame(ui.ctx(), rect.size(), ui.ctx().pixels_per_point())
                    });
                    if let Some(texture) = frame {
                        egui::Image::from_texture(egui::load::SizedTexture::new(
                            texture,
                            rect.size(),
                        ))
                        .fit_to_exact_size(rect.size())
                        .corner_radius(14.0)
                        .paint_at(ui, rect);
                    }
                    self.video_overlay(ui, rect, false, false);
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                    return false;
                }
            }

            if let Some(poster) = &post.poster {
                paint_image(ui, rect, poster, 14.0);
            }
            painter.rect_filled(rect, 14.0, Color32::from_black_alpha(40));
            let center = rect.center();
            let accent = ui.visuals().hyperlink_color;
            painter.circle_filled(
                center,
                38.0,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 235),
            );
            let luminance =
                0.299 * accent.r() as f32 + 0.587 * accent.g() as f32 + 0.114 * accent.b() as f32;
            let icon_color = if luminance > 150.0 {
                Color32::BLACK
            } else {
                Color32::WHITE
            };
            painter.add(Shape::convex_polygon(
                vec![
                    center + Vec2::new(-10.0, -15.0),
                    center + Vec2::new(18.0, 0.0),
                    center + Vec2::new(-10.0, 15.0),
                ],
                icon_color,
                Stroke::NONE,
            ));
            painter.text(
                Pos2::new(center.x, center.y + 56.0),
                Align2::CENTER_TOP,
                if response.hovered() && self.prefers_embedded() {
                    "Play in Seshat"
                } else {
                    "Play video"
                },
                FontId::proportional(13.0),
                Color32::from_white_alpha(230),
            );
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            response.clicked()
        } else {
            Frame::NONE
                .fill(Color32::from_rgb(24, 24, 24))
                .corner_radius(14.0)
                .inner_margin(Margin::symmetric(30, 30))
                .show(ui, |ui| {
                    ui.set_min_height((height - 60.0).max(180.0));
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.add(egui::Label::new(
                            RichText::new("TEXT POST")
                                .size(10.0)
                                .strong()
                                .color(ui.visuals().hyperlink_color),
                        ));
                        ui.add_space(5.0);
                        ui.add(egui::Label::new(
                            RichText::new(&post.title)
                                .size(28.0)
                                .strong()
                                .color(Color32::WHITE),
                        ));
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(first_paragraph(&post.description))
                                    .size(15.0)
                                    .color(Color32::from_white_alpha(205)),
                            )
                            .wrap(),
                        );
                    });
                });
            false
        }
    }

    fn video_overlay(&mut self, ui: &mut Ui, rect: Rect, fullscreen: bool, theater: bool) {
        let state = match self.embedded.as_ref() {
            Some(player) => player.state(),
            None => return,
        };
        let now = Instant::now();
        let pointer = ui.ctx().input(|input| input.pointer.hover_pos());
        let inside = pointer
            .map(|position| rect.contains(position))
            .unwrap_or(false);
        let moved = ui.ctx().input(|input| input.pointer.delta() != Vec2::ZERO);
        if inside && moved {
            self.video_activity = now;
        }
        let recently = now.duration_since(self.video_activity) < Duration::from_secs(3);
        let target = if state.paused || recently { 1.0 } else { 0.0 };
        let delta = ui.ctx().input(|input| input.stable_dt).clamp(0.0, 0.1);
        self.video_controls_opacity +=
            (target - self.video_controls_opacity) * (delta * 9.0).min(1.0);
        if (self.video_controls_opacity - target).abs() < 0.01 {
            self.video_controls_opacity = target;
        }
        let alpha = self.video_controls_opacity;

        if alpha <= 0.01 {
            self.set_cursor_hidden(fullscreen || theater, ui.ctx());
            if inside
                && ui
                    .ctx()
                    .input(|input| input.pointer.button_clicked(egui::PointerButton::Primary))
            {
                self.video_activity = now;
                if let Some(player) = self.embedded.as_ref() {
                    player.set_paused(!state.paused);
                }
                ui.ctx().request_repaint();
            }
            return;
        }
        self.set_cursor_hidden(false, ui.ctx());

        let painter = ui.painter_at(rect);
        let gradient_height = 132.0f32.min(rect.height() * 0.6);
        for band in 0..12 {
            let start = band as f32 / 12.0;
            let end = (band + 1) as f32 / 12.0;
            let strength = end * end * 215.0 * alpha;
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(rect.left(), rect.bottom() - gradient_height * (1.0 - start)),
                    Pos2::new(rect.right(), rect.bottom() - gradient_height * (1.0 - end)),
                ),
                0.0,
                Color32::from_black_alpha(strength as u8),
            );
        }

        let row = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.bottom() - 34.0),
            Vec2::new((rect.width() - 32.0).max(180.0), 40.0),
        );
        let white = |value: f32| Color32::from_white_alpha((value * alpha) as u8);
        let duration = state.duration.max(0.0);
        let position = self
            .video_seek_preview
            .unwrap_or(state.time)
            .clamp(0.0, duration.max(0.001));

        let mut toggle_pause = false;
        let mut toggle_mute = false;
        let mut toggle_captions = false;
        let mut toggle_theater = false;
        let mut toggle_fullscreen = false;
        let mut caption_popup_rect: Option<Rect> = None;
        let mut seek_to: Option<f64> = None;
        let mut volume_to: Option<f64> = None;

        let play_rect = Rect::from_center_size(
            Pos2::new(row.left() + 18.0, row.center().y),
            Vec2::splat(36.0),
        );
        if overlay_button(
            ui,
            play_rect,
            "video-play",
            if state.paused {
                PlayerButton::Play
            } else {
                PlayerButton::Pause
            },
            alpha,
            state.paused,
            if state.paused { "Play" } else { "Pause" },
        )
        .clicked()
        {
            toggle_pause = true;
        }

        let time_x = row.left() + 44.0;
        painter.text(
            Pos2::new(time_x, row.center().y),
            Align2::LEFT_CENTER,
            format_time(position),
            FontId::monospace(11.5),
            white(225.0),
        );

        let trailing = if fullscreen { 202.0 } else { 244.0 };
        let duration_width = 44.0;
        let seek_left = time_x + 46.0 + 10.0;
        let seek_width = (row.right() - trailing - duration_width - 8.0 - seek_left).max(52.0);
        let seek_rect = Rect::from_min_max(
            Pos2::new(seek_left, row.center().y - 10.0),
            Pos2::new(seek_left + seek_width, row.center().y + 10.0),
        );
        let seek_response = ui.interact(
            seek_rect,
            ui.scope_id().with("video-seek"),
            Sense::click_and_drag(),
        );
        if seek_response.dragged() || seek_response.clicked() {
            if let Some(position) = seek_response.interact_pointer_pos() {
                let fraction =
                    ((position.x - seek_rect.left()) / seek_rect.width()).clamp(0.0, 1.0);
                self.video_seek_preview = Some(fraction as f64 * duration);
                seek_to = Some(fraction as f64 * duration);
            }
        }
        if seek_response.drag_stopped() {
            self.video_seek_preview = None;
        }
        let shown_fraction = if duration > 0.0 {
            (position / duration) as f32
        } else {
            0.0
        };
        let track_y = row.center().y;
        painter.line_segment(
            [
                Pos2::new(seek_left, track_y),
                Pos2::new(seek_left + seek_width, track_y),
            ],
            Stroke::new(3.0, white(70.0)),
        );
        painter.line_segment(
            [
                Pos2::new(seek_left, track_y),
                Pos2::new(seek_left + seek_width * shown_fraction, track_y),
            ],
            Stroke::new(3.0, white(235.0)),
        );
        if seek_response.hovered() || seek_response.dragged() {
            painter.circle_filled(
                Pos2::new(seek_left + seek_width * shown_fraction, track_y),
                5.0,
                white(255.0),
            );
        }
        painter.text(
            Pos2::new(seek_left + seek_width + 8.0, row.center().y),
            Align2::LEFT_CENTER,
            format_time(duration),
            FontId::monospace(11.5),
            white(170.0),
        );

        let volume_x = row.right() - trailing;
        let mute_rect = Rect::from_center_size(
            Pos2::new(volume_x + 17.0, row.center().y),
            Vec2::splat(36.0),
        );
        if overlay_button(
            ui,
            mute_rect,
            "video-mute",
            if self.player_muted {
                PlayerButton::Muted
            } else {
                PlayerButton::Volume
            },
            alpha,
            self.player_muted,
            if self.player_muted { "Unmute" } else { "Mute" },
        )
        .clicked()
        {
            toggle_mute = true;
        }
        let volume_bar = Rect::from_min_max(
            Pos2::new(volume_x + 42.0, row.center().y - 10.0),
            Pos2::new(volume_x + 112.0, row.center().y + 10.0),
        );
        let volume_response = ui.interact(
            volume_bar,
            ui.scope_id().with("video-volume"),
            Sense::click_and_drag(),
        );
        let mut volume = self.player_volume.clamp(0.0, 100.0);
        if volume_response.dragged() || volume_response.clicked() {
            if let Some(position) = volume_response.interact_pointer_pos() {
                let fraction =
                    ((position.x - volume_bar.left()) / volume_bar.width()).clamp(0.0, 1.0);
                volume = fraction as f64 * 100.0;
                volume_to = Some(volume);
            }
        }
        painter.line_segment(
            [
                Pos2::new(volume_bar.left(), track_y),
                Pos2::new(volume_bar.right(), track_y),
            ],
            Stroke::new(3.0, white(70.0)),
        );
        painter.line_segment(
            [
                Pos2::new(volume_bar.left(), track_y),
                Pos2::new(
                    volume_bar.left() + volume_bar.width() * (volume / 100.0) as f32,
                    track_y,
                ),
            ],
            Stroke::new(3.0, white(235.0)),
        );
        if volume_response.hovered() || volume_response.dragged() {
            painter.circle_filled(
                Pos2::new(
                    volume_bar.left() + volume_bar.width() * (volume / 100.0) as f32,
                    track_y,
                ),
                4.5,
                white(255.0),
            );
        }

        let captions_rect = Rect::from_center_size(
            Pos2::new(volume_x + 143.0, row.center().y),
            Vec2::splat(36.0),
        );
        let captions_response = overlay_button(
            ui,
            captions_rect,
            "video-cc",
            PlayerButton::Captions,
            alpha,
            self.player_captions,
            if self.player_captions {
                "Turn captions off"
            } else {
                "Turn captions on"
            },
        );
        if captions_response.clicked() {
            toggle_captions = true;
        }
        if !fullscreen {
            let theater_rect = Rect::from_center_size(
                Pos2::new(volume_x + 185.0, row.center().y),
                Vec2::splat(36.0),
            );
            if overlay_button(
                ui,
                theater_rect,
                "video-theater",
                PlayerButton::Theater,
                alpha,
                theater,
                if theater {
                    "Exit theater (T)"
                } else {
                    "Theater mode (T)"
                },
            )
            .clicked()
            {
                toggle_theater = true;
            }
        }
        let fullscreen_rect = Rect::from_center_size(
            Pos2::new(
                volume_x + if fullscreen { 185.0 } else { 227.0 },
                row.center().y,
            ),
            Vec2::splat(36.0),
        );
        if overlay_button(
            ui,
            fullscreen_rect,
            "video-fullscreen",
            if fullscreen {
                PlayerButton::ExitFullscreen
            } else {
                PlayerButton::Fullscreen
            },
            alpha,
            false,
            if fullscreen {
                "Exit fullscreen (Esc)"
            } else {
                "Fullscreen"
            },
        )
        .clicked()
        {
            toggle_fullscreen = true;
        }

        if captions_response.hovered() || self.caption_timing_open {
            let mut delay = self.player_caption_delay;
            let popup_width = 236.0;
            let popup_height = 130.0;
            let position = Pos2::new(
                (captions_rect.center().x - popup_width * 0.5)
                    .clamp(rect.left() + 8.0, rect.right() - popup_width - 8.0),
                (captions_rect.top() - popup_height - 10.0).max(rect.top() + 8.0),
            );
            let area = egui::Area::new(egui::Id::unique("caption-timing-popup"))
                .fixed_pos(position)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    Frame::NONE
                        .fill(Color32::from_black_alpha(230))
                        .corner_radius(10.0)
                        .inner_margin(Margin::symmetric(12, 10))
                        .stroke(Stroke::new(1.0, Color32::from_white_alpha(28)))
                        .show(ui, |ui| {
                            ui.set_width(popup_width - 24.0);
                            ui.visuals_mut().override_text_color = Some(Color32::WHITE);
                            ui.spacing_mut().slider_width = popup_width - 48.0;
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(
                                    RichText::new("Caption timing").size(12.0).strong(),
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add(egui::Label::new(
                                        RichText::new(format!("{delay:+.1}s"))
                                            .size(11.0)
                                            .color(Color32::from_white_alpha(190)),
                                    ));
                                });
                            });
                            ui.add_space(4.0);
                            ui.add(
                                egui::Slider::new(&mut delay, -10.0..=10.0)
                                    .step_by(0.1)
                                    .show_value(false),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.button("-0.5s").clicked() {
                                    delay -= 0.5;
                                }
                                if ui.button("Reset").clicked() {
                                    delay = 0.0;
                                }
                                if ui.button("+0.5s").clicked() {
                                    delay += 0.5;
                                }
                            });
                            ui.add(egui::Label::new(
                                RichText::new("Positive delays captions.")
                                    .size(9.5)
                                    .color(Color32::from_white_alpha(145)),
                            ));
                        });
                });
            let popup_rect = area.response.rect;
            caption_popup_rect = Some(popup_rect);
            let popup_hovered = ui
                .ctx()
                .input(|input| input.pointer.hover_pos())
                .is_some_and(|position| popup_rect.contains(position));
            self.caption_timing_open = captions_response.hovered() || popup_hovered;
            let delay = delay.clamp(-10.0, 10.0);
            if (delay - self.player_caption_delay).abs() > 0.001 {
                self.player_caption_delay = delay;
                if let Some(player) = self.embedded.as_ref() {
                    player.set_caption_delay(delay);
                }
                self.video_activity = now;
            }
        } else {
            self.caption_timing_open = false;
        }

        if inside {
            let click = ui
                .ctx()
                .input(|input| input.pointer.button_clicked(egui::PointerButton::Primary));
            if let Some(position) = pointer {
                if click
                    && !row.contains(position)
                    && !caption_popup_rect.is_some_and(|popup| popup.contains(position))
                {
                    toggle_pause = true;
                    self.video_activity = now;
                }
            }
        }

        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.ctx().input(|input| input.key_pressed(egui::Key::Space)) {
                toggle_pause = true;
            }
            if ui
                .ctx()
                .input(|input| input.key_pressed(egui::Key::ArrowLeft))
            {
                seek_to = Some((state.time - 5.0).max(0.0));
            }
            if ui
                .ctx()
                .input(|input| input.key_pressed(egui::Key::ArrowRight))
            {
                seek_to = Some((state.time + 5.0).min(duration));
            }
            if !fullscreen && ui.ctx().input(|input| input.key_pressed(egui::Key::T)) {
                toggle_theater = true;
            }
        }

        if let Some(player) = self.embedded.as_ref() {
            if toggle_pause {
                player.set_paused(!state.paused);
                self.video_activity = Instant::now();
            }
            if let Some(seconds) = seek_to {
                player.seek(seconds);
                self.video_activity = Instant::now();
            }
            if let Some(volume) = volume_to {
                self.player_volume = volume;
                player.set_volume(volume);
                self.video_activity = Instant::now();
            }
            if toggle_mute {
                self.player_muted = !self.player_muted;
                player.set_muted(self.player_muted);
                self.video_activity = Instant::now();
            }
            if toggle_captions {
                self.player_captions = !self.player_captions;
                player.set_captions(self.player_captions);
                self.video_activity = Instant::now();
            }
        }
        if toggle_theater {
            let ctx = ui.ctx().clone();
            if theater {
                self.leave_video_theater(&ctx);
            } else {
                self.enter_video_theater(&ctx);
            }
        }
        if toggle_fullscreen {
            let ctx = ui.ctx().clone();
            if fullscreen {
                self.leave_video_fullscreen(&ctx);
            } else {
                self.enter_video_fullscreen(&ctx);
            }
        }
    }

    fn set_cursor_hidden(&mut self, hidden: bool, ctx: &egui::Context) {
        if self.video_cursor_hidden == hidden {
            return;
        }
        self.video_cursor_hidden = hidden;
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!hidden));
    }

    fn enter_video_fullscreen(&mut self, ctx: &egui::Context) {
        self.video_fullscreen = true;
        self.video_theater = false;
        self.video_activity = Instant::now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        ctx.request_repaint();
    }

    fn leave_video_fullscreen(&mut self, ctx: &egui::Context) {
        self.video_fullscreen = false;
        self.video_seek_preview = None;
        self.set_cursor_hidden(false, ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        ctx.request_repaint();
    }

    fn enter_video_theater(&mut self, ctx: &egui::Context) {
        self.video_theater = true;
        self.video_activity = Instant::now();
        ctx.request_repaint();
    }

    fn leave_video_theater(&mut self, ctx: &egui::Context) {
        self.video_theater = false;
        self.video_seek_preview = None;
        self.set_cursor_hidden(false, ctx);
        ctx.request_repaint();
    }

    fn fullscreen_player(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.leave_video_fullscreen(&ctx);
            return;
        }
        let Some(player) = self.embedded.as_ref() else {
            self.leave_video_fullscreen(&ctx);
            return;
        };
        if player.is_finished() {
            self.stop_video();
            self.leave_video_fullscreen(&ctx);
            return;
        }
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        let frame = self
            .embedded
            .as_mut()
            .and_then(|player| player.frame(&ctx, rect.size(), ctx.pixels_per_point()));
        if let Some(texture) = frame {
            ui.painter().image(
                texture,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        self.video_overlay(ui, rect, true, false);
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn theater_player(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.leave_video_theater(&ctx);
            return;
        }
        let Some(player) = self.embedded.as_ref() else {
            self.leave_video_theater(&ctx);
            return;
        };
        if player.is_finished() {
            self.stop_video();
            self.leave_video_theater(&ctx);
            return;
        }
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        let frame = self
            .embedded
            .as_mut()
            .and_then(|player| player.frame(&ctx, rect.size(), ctx.pixels_per_point()));
        if let Some(texture) = frame {
            ui.painter().image(
                texture,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        self.video_overlay(ui, rect, false, true);
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn footer(&self, ui: &mut Ui) {
        ui.add_space(32.0);
        ui.separator();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new(format!(
                    "{} {} · {} posts",
                    self.catalog.channels.len(),
                    if self.catalog.channels.len() == 1 {
                        "channel"
                    } else {
                        "channels"
                    },
                    self.catalog.posts.len()
                ))
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!("Local archive · {}", self.data_dir.display()))
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                ));
            });
        });
    }

    fn loading_view(&self, ui: &mut Ui) {
        ui.add_space((ui.available_height() * 0.24).max(40.0));
        ui.vertical_centered(|ui| {
            let (logo_rect, _) = ui.allocate_exact_size(Vec2::new(78.0, 78.0), Sense::hover());
            paint_texture_fit(ui, logo_rect, &self.logo_star);
            ui.add_space(18.0);
            ui.add(egui::Label::new(
                RichText::new("Opening your archive").size(22.0).strong(),
            ));
            ui.add_space(10.0);
            ui.spinner();
            ui.add_space(10.0);
            ui.add(egui::Label::new(
                RichText::new("Reading channels, artwork, and saved progress...")
                    .size(12.0)
                    .color(ui.visuals().weak_text_color()),
            ));
        });
    }

    fn welcome_view(&mut self, ui: &mut Ui) {
        let mut get_started = false;
        let mut open_settings = false;

        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            Frame::NONE
                .fill(Color32::from_rgb(18, 18, 18))
                .corner_radius(18.0)
                .inner_margin(Margin::symmetric(34, 32))
                .stroke(Stroke::new(1.0, Color32::from_white_alpha(18)))
                .show(ui, |ui| {
                    ui.set_width(700.0);
                    ui.vertical_centered(|ui| {
                        let (logo_rect, _) = ui.allocate_exact_size(
                            Vec2::new(86.0, 128.0),
                            Sense::hover(),
                        );
                        self.draw_logo_full(ui, logo_rect);
                        ui.add_space(12.0);
                        ui.add(egui::Label::new(
                            RichText::new("Welcome to Seshat Archive")
                                .size(30.0)
                                .strong()
                                .color(Color32::WHITE),
                        ));
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Seshat is a private, native library for your exported Patreon archive. \
                                     It turns channel folders into a gallery, adds search and channel pages, \
                                     and opens videos in your preferred player.",
                                )
                                .size(14.0)
                                .color(Color32::from_white_alpha(205)),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Get started by downloading a creator into a new archive, or choose an \
                                     existing archive folder from settings.",
                                )
                                .size(12.5)
                                .color(Color32::from_white_alpha(165)),
                            )
                            .wrap(),
                        );
                        ui.add_space(22.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Get Started")
                                        .size(15.0)
                                        .strong()
                                        .color(Color32::BLACK),
                                )
                                .fill(Color32::WHITE)
                                .corner_radius(21.0)
                                .min_size(Vec2::new(190.0, 42.0)),
                            )
                            .clicked()
                        {
                            get_started = true;
                        }
                        ui.add_space(9.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("I already have a Seshat archive")
                                        .size(12.0)
                                        .color(Color32::from_white_alpha(190)),
                                )
                                .fill(Color32::from_rgb(38, 38, 38))
                                .corner_radius(15.0)
                                .min_size(Vec2::new(280.0, 32.0)),
                            )
                            .clicked()
                        {
                            open_settings = true;
                        }
                    });
                });
        });

        if get_started {
            self.download_open = true;
            self.download_scroll_reset = true;
            self.downloader_exe = downloader::find_downloader();
            self.ffmpeg_exe = downloader::find_ffmpeg();
        }
        if open_settings {
            self.settings_tab = SettingsTab::Library;
            self.settings_open = true;
        }
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((message, started)) = &self.notice else {
            return;
        };
        if started.elapsed() > Duration::from_secs(5) {
            self.notice = None;
            return;
        }
        let message = message.clone();
        egui::Area::new(egui::Id::unique("seshat-toast"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -22.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(Color32::from_rgb(28, 28, 28))
                    .corner_radius(10.0)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(22)))
                    .show(ui, |ui| {
                        ui.set_min_width(280.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(message).color(Color32::from_rgb(240, 240, 240)),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(300));
    }
}

impl eframe::App for SeshatApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let _bench_frame = BenchFrame::start(!self.catalog_loading);
        let ctx = ui.ctx().clone();
        if self.settings_open
            || self.download_open
            || self.channel_settings.is_some()
            || self.reason_edit.is_some()
            || self.delete_channel.is_some()
        {
            if let Some(player) = self.embedded.as_ref() {
                if !player.state().paused {
                    player.set_paused(true);
                }
            }
        }
        self.poll_catalog_load(&ctx);
        self.refresh_display_required();
        self.tick_watch_progress();
        self.poll_patreon_login(&ctx);
        self.poll_cache_size(&ctx);
        if !self.catalog_loading && !self.startup_updates_started && !bench_enabled() {
            self.startup_updates_started = true;
            self.enqueue_auto_updates(false);
        }
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let bg = ctx.style_of(theme).visuals.panel_fill;

        if self.catalog_loading {
            egui::Panel::top("seshat-titlebar")
                .frame(Frame::NONE.fill(bg))
                .show_separator_line(false)
                .show(ui, |ui| self.titlebar(ui));
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(bg))
                .show(ui, |ui| self.loading_view(ui));
            resize_handles(ui);
            return;
        }

        if self.video_fullscreen
            && (self.embedded.is_none() || !matches!(self.view, View::Watch(_)))
        {
            self.leave_video_fullscreen(&ctx);
        }
        if self.video_fullscreen {
            self.fullscreen_player(ui);
            return;
        }
        if self.video_theater && (self.embedded.is_none() || !matches!(self.view, View::Watch(_))) {
            self.leave_video_theater(&ctx);
        }

        egui::Panel::top("seshat-titlebar")
            .frame(Frame::NONE.fill(bg))
            .show_separator_line(false)
            .show(ui, |ui| self.titlebar(ui));

        if self.video_theater {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(Color32::BLACK))
                .show(ui, |ui| self.theater_player(ui));
        } else {
            egui::Panel::top("seshat-header")
                .frame(Frame::NONE.fill(bg).inner_margin(Margin {
                    left: 20,
                    right: 20,
                    top: 2,
                    bottom: 8,
                }))
                .show(ui, |ui| self.header(ui));

            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(bg).inner_margin(Margin::symmetric(20, 14)))
                .show(ui, |ui| {
                    if self.settings_open
                        || self.download_open
                        || self.channel_settings.is_some()
                        || self.reason_edit.is_some()
                        || self.delete_channel.is_some()
                    {
                        return;
                    }
                    let key = self.view_key();
                    ScrollArea::vertical()
                        .id_salt(key)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let available = ui.available_width();
                            let max_width = 1660.0;
                            let pad = ((available - max_width) / 2.0).max(0.0);
                            ui.horizontal_top(|ui| {
                                ui.add_space(pad);
                                ui.vertical(|ui| {
                                    ui.set_width(available.min(max_width));
                                    if self.catalog.channels.is_empty() {
                                        self.welcome_view(ui);
                                        return;
                                    }
                                    match self.view.clone() {
                                        View::Home => self.home(ui),
                                        View::Channels => self.channels_view(ui),
                                        View::Bookmarks => self.bookmarks_view(ui),
                                        View::History => self.history_view(ui),
                                        View::Channel(id) => self.channel_view(ui, &id),
                                        View::Watch(id) => self.watch_view(ui, &id),
                                    }
                                });
                            });
                        });
                });
        }

        self.poll_download_tasks(&ctx);
        self.poll_verify(&ctx);
        self.poll_update_tasks(&ctx);
        if self.settings_open && self.settings_tab == SettingsTab::Health {
            self.refresh_health_cache(false);
        }
        self.toast(&ctx);
        self.settings_modal(&ctx);
        self.download_modal(&ctx);
        self.channel_settings_modal(&ctx);
        self.reason_modal(&ctx);
        self.delete_channel_modal(&ctx);
        self.update_banner(&ctx);
        self.tour_modal(&ctx);
        resize_handles(ui);
    }
}

impl Drop for SeshatApp {
    fn drop(&mut self) {
        self.save_current_progress();
        self.watch_state.save();
        if self.display_required {
            power::set_display_required(false);
        }
    }
}

/* --------------------------------------------------------------------------
Painting helpers
-------------------------------------------------------------------------- */

fn load_logo_texture(ctx: &egui::Context, bytes: &[u8], name: &str) -> egui::TextureHandle {
    let image = image::load_from_memory(bytes)
        .expect("embedded Seshat logo should decode")
        .to_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR)
}

fn paint_texture_fit(ui: &Ui, bounds: Rect, texture: &egui::TextureHandle) {
    let texture_size = texture.resolution_vec2();
    let scale = (bounds.width() / texture_size.x).min(bounds.height() / texture_size.y);
    let size = texture_size * scale;
    let destination = Rect::from_center_size(bounds.center(), size);
    egui::Image::from_texture(texture).paint_at(ui, destination);
}

fn resize_handles(ui: &mut Ui) {
    let viewport = ui.ctx().viewport_rect();
    let edge = 5.0;
    let corner = 10.0;
    let left = viewport.left();
    let top = viewport.top();
    let right = viewport.right();
    let bottom = viewport.bottom();

    let handles = [
        (
            Rect::from_min_max(
                Pos2::new(left + corner, top),
                Pos2::new(right - corner, top + edge),
            ),
            egui::ResizeDirection::North,
            egui::CursorIcon::ResizeVertical,
            "north",
        ),
        (
            Rect::from_min_max(
                Pos2::new(left + corner, bottom - edge),
                Pos2::new(right - corner, bottom),
            ),
            egui::ResizeDirection::South,
            egui::CursorIcon::ResizeVertical,
            "south",
        ),
        (
            Rect::from_min_max(
                Pos2::new(left, top + corner),
                Pos2::new(left + edge, bottom - corner),
            ),
            egui::ResizeDirection::West,
            egui::CursorIcon::ResizeHorizontal,
            "west",
        ),
        (
            Rect::from_min_max(
                Pos2::new(right - edge, top + corner),
                Pos2::new(right, bottom - corner),
            ),
            egui::ResizeDirection::East,
            egui::CursorIcon::ResizeHorizontal,
            "east",
        ),
        (
            Rect::from_min_max(Pos2::new(left, top), Pos2::new(left + corner, top + corner)),
            egui::ResizeDirection::NorthWest,
            egui::CursorIcon::ResizeNwSe,
            "north-west",
        ),
        (
            Rect::from_min_max(
                Pos2::new(right - corner, top),
                Pos2::new(right, top + corner),
            ),
            egui::ResizeDirection::NorthEast,
            egui::CursorIcon::ResizeNeSw,
            "north-east",
        ),
        (
            Rect::from_min_max(
                Pos2::new(left, bottom - corner),
                Pos2::new(left + corner, bottom),
            ),
            egui::ResizeDirection::SouthWest,
            egui::CursorIcon::ResizeNeSw,
            "south-west",
        ),
        (
            Rect::from_min_max(
                Pos2::new(right - corner, bottom - corner),
                Pos2::new(right, bottom),
            ),
            egui::ResizeDirection::SouthEast,
            egui::CursorIcon::ResizeNwSe,
            "south-east",
        ),
    ];

    for (rect, direction, cursor, name) in handles {
        let response = ui.interact(
            rect,
            ui.scope_id().with(("resize-handle", name)),
            Sense::drag(),
        );
        if response.drag_started() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(cursor);
        }
    }
}

fn channel_posts_url(value: &str) -> String {
    let trimmed = value.trim().trim_end_matches('/');
    if trimmed.contains('?') || trimmed.ends_with("/posts") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/posts")
    }
}

fn is_patreon_url(value: &str) -> bool {
    let lower = value.trim().to_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && lower.contains("patreon.com/")
}

fn friendly_download_error(error: String) -> String {
    let lower = error.to_lowercase();
    if lower.contains("not logged in") || (lower.contains("login") && lower.contains("error")) {
        "Patreon sign-in is required. Open Download > Setup & tools > Sign in to Patreon, then close the Chrome window.".to_owned()
    } else if lower.contains("background chrome") || lower.contains("browser profile") {
        "Could not start the background Patreon browser. Close any Chrome windows opened for Patreon sign-in, then try again.".to_owned()
    } else {
        error
    }
}

fn format_eta(progress: f32, started: Instant) -> Option<String> {
    let progress = progress.clamp(0.0, 1.0);
    if progress < 0.02 {
        return None;
    }
    let elapsed = started.elapsed().as_secs_f32();
    if elapsed < 1.0 {
        return None;
    }
    let remaining = (elapsed / progress - elapsed).max(0.0).round() as u64;
    Some(if remaining < 60 {
        format!("{remaining}s left")
    } else if remaining < 3600 {
        format!("{}m {:02}s left", remaining / 60, remaining % 60)
    } else {
        format!("{}h {:02}m left", remaining / 3600, (remaining % 3600) / 60)
    })
}

fn format_unix(epoch: u64) -> String {
    if epoch == 0 {
        return "never".to_owned();
    }
    let days = (epoch / 86_400) as i64;
    let seconds = epoch % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        seconds / 3600,
        (seconds % 3600) / 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

fn count_quarantine_files(data_dir: &Path) -> usize {
    let Ok(channels) = fs::read_dir(data_dir) else {
        return 0;
    };
    let mut total = 0;
    for channel in channels.flatten() {
        if !channel.path().is_dir() {
            continue;
        }
        let Ok(files) = fs::read_dir(channel.path().join("quarantine")) else {
            continue;
        };
        total += files
            .flatten()
            .filter(|entry| entry.path().is_file())
            .count();
    }
    total
}

fn format_bytes(size: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let size = size as f64;
    if size >= GIB {
        format!("{:.2} GB", size / GIB)
    } else if size >= MIB {
        format!("{:.1} MB", size / MIB)
    } else if size >= KIB {
        format!("{:.1} KB", size / KIB)
    } else {
        format!("{size:.0} B")
    }
}

fn provenance_panel(ui: &mut Ui, record: &manifest::PostRecord) -> bool {
    let mut copy = false;
    let mut edit_reason = false;
    Frame::NONE
        .fill(ui.visuals().widgets.inactive.bg_fill)
        .corner_radius(12.0)
        .inner_margin(Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(
                    RichText::new("Custody record").size(13.0).strong(),
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Copy report").clicked() {
                        copy = true;
                    }
                    if ui.small_button("Edit reason").clicked() {
                        edit_reason = true;
                    }
                });
            });
            ui.add_space(6.0);
            let total = record.files.iter().map(|file| file.size).sum::<u64>();
            let present = record.files.iter().filter(|file| file.present).count();
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Captured {} | {present}/{} files | {}",
                        format_unix(record.captured_at),
                        record.files.len(),
                        format_bytes(total)
                    ))
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
                )
                .wrap(),
            );
            if record.expected_duration > 0.0 {
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "Source duration: {:.1}s",
                        record.expected_duration
                    ))
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
                ));
            }
            if record.human_reason.is_empty() || record.human_reason == "unrecorded" {
                ui.add(egui::Label::new(
                    RichText::new("Reason: unrecorded (not inferred)")
                        .size(11.0)
                        .color(Color32::from_rgb(214, 170, 92)),
                ));
            } else {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Reason: {}", record.human_reason))
                            .size(11.0)
                            .color(ui.visuals().weak_text_color()),
                    )
                    .wrap(),
                );
            }
            if record.files.iter().any(|file| !file.present) {
                ui.add(
                    egui::Label::new(
                        RichText::new("One or more recorded files are missing from disk.")
                            .size(11.0)
                            .color(Color32::from_rgb(214, 170, 92)),
                    )
                    .wrap(),
                );
            }
            ui.add_space(5.0);
            for file in record.files.iter().filter(|file| file.present).take(8) {
                let hash = file
                    .hash
                    .as_deref()
                    .map(|hash| hash.chars().take(12).collect::<String>())
                    .unwrap_or_else(|| "unhashed".to_owned());
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{} | {} | {hash}",
                        file.kind,
                        format_bytes(file.size)
                    ))
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
                ));
            }
            ui.add_space(4.0);
            match &record.transform {
                Some(transform) => ui.add(egui::Label::new(
                    RichText::new(format!(
                        "Transform: {} on {}",
                        transform.tool,
                        format_unix(transform.completed_at)
                    ))
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
                )),
                None => ui.add(egui::Label::new(
                    RichText::new("Transform: none recorded")
                        .size(10.5)
                        .color(ui.visuals().weak_text_color()),
                )),
            };
            ui.add(
                egui::Label::new(
                    RichText::new(match record.verified_at {
                        Some(at) => format!("Last verified: {}", format_unix(at)),
                        None => "Last verified: never. Run Verify files in Settings > Health."
                            .to_owned(),
                    })
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Attestation: self-attested by Seshat. This detects accidental drift, not a compromised process.",
                    )
                    .size(10.0)
                    .color(ui.visuals().weak_text_color()),
                )
                .wrap(),
            );
        });
    if copy {
        let mut report = String::new();
        report.push_str("Seshat custody record\n");
        report.push_str("Attestation: self_attested\n");
        report.push_str(&format!("Title: {}\n", record.title));
        report.push_str(&format!("Source: {}\n", record.source_url));
        report.push_str(&format!("Captured: {}\n", format_unix(record.captured_at)));
        report.push_str(&format!("Reason: {}\n", record.human_reason));
        if record.expected_duration > 0.0 {
            report.push_str(&format!(
                "Expected duration: {:.1}s\n",
                record.expected_duration
            ));
        }
        for file in &record.files {
            report.push_str(&format!(
                "File: {} | {} | {} | present={} | sha256={}\n",
                file.kind,
                file.path,
                format_bytes(file.size),
                file.present,
                file.hash.as_deref().unwrap_or("none")
            ));
        }
        if let Some(transform) = &record.transform {
            report.push_str(&format!(
                "Transform: {} | {} | {}\n",
                transform.tool,
                format_unix(transform.completed_at),
                transform.command
            ));
        }
        if let Some(at) = record.verified_at {
            report.push_str(&format!("Verified: {}\n", format_unix(at)));
        }
        ui.ctx().copy_text(report);
    }
    edit_reason
}

fn update_primary_button(ui: &mut Ui, label: &str, dark: bool) -> egui::Response {
    let (fill, text) = if dark {
        (Color32::WHITE, Color32::BLACK)
    } else {
        (Color32::from_rgb(24, 24, 24), Color32::WHITE)
    };
    ui.add(
        egui::Button::new(RichText::new(label).strong().color(text))
            .fill(fill)
            .corner_radius(8.0)
            .min_size(Vec2::new(118.0, 32.0)),
    )
}

fn thin_progress_bar(ui: &mut Ui, progress: f32, label: &str, eta: Option<&str>) {
    let progress = progress.clamp(0.0, 1.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(
                RichText::new(label)
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
            )
            .truncate(),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut status = format!("{:.0}%", progress * 100.0);
            if let Some(eta) = eta {
                status.push_str("  ·  ");
                status.push_str(eta);
            }
            ui.add(egui::Label::new(
                RichText::new(status)
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
            ));
        });
    });
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    let track = Rect::from_min_size(rect.min, Vec2::new(width, 3.0));
    ui.painter().rect_filled(
        track,
        1.5,
        if ui.visuals().dark_mode {
            Color32::from_white_alpha(28)
        } else {
            Color32::from_black_alpha(24)
        },
    );
    let fill = Rect::from_min_size(track.min, Vec2::new(width * progress, 3.0));
    ui.painter().rect_filled(
        fill,
        1.5,
        if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::from_rgb(24, 24, 24)
        },
    );
    ui.add_space(3.0);
}

fn note_box(ui: &mut Ui, visuals: &egui::Visuals, text: &str) {
    let dark = visuals.dark_mode;
    let fill = if dark {
        Color32::from_rgb(33, 30, 24)
    } else {
        Color32::from_rgb(252, 247, 234)
    };
    let color = if dark {
        Color32::from_rgb(224, 211, 180)
    } else {
        Color32::from_rgb(94, 73, 27)
    };
    Frame::NONE
        .fill(fill)
        .corner_radius(9.0)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap());
        });
}

fn download_hero(
    ui: &mut Ui,
    installed: bool,
    github_mark: &egui::TextureHandle,
    open_github: &mut bool,
) {
    Frame::NONE
        .fill(Color32::from_rgb(22, 22, 22))
        .corner_radius(13.0)
        .inner_margin(Margin::symmetric(18, 15))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(52.0, 52.0), Sense::hover());
                let painter = ui.painter();
                painter.circle_filled(icon_rect.center(), 26.0, Color32::from_white_alpha(18));
                let stroke = Stroke::new(1.7, Color32::WHITE);
                let center = icon_rect.center();
                painter.line_segment(
                    [
                        Pos2::new(center.x, center.y - 11.0),
                        Pos2::new(center.x, center.y + 4.0),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(center.x - 5.5, center.y - 1.0),
                        Pos2::new(center.x, center.y + 4.5),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(center.x + 5.5, center.y - 1.0),
                        Pos2::new(center.x, center.y + 4.5),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(center.x - 8.0, center.y + 9.0),
                        Pos2::new(center.x + 8.0, center.y + 9.0),
                    ],
                    stroke,
                );

                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(
                        RichText::new("PatreonDownloader")
                            .size(21.0)
                            .strong()
                            .color(Color32::WHITE),
                    ));
                    ui.add(egui::Label::new(
                        RichText::new("by AlexCSDev · MIT license")
                            .size(11.0)
                            .color(Color32::from_white_alpha(165)),
                    ));
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if github_button(ui, github_mark)
                        .on_hover_text("Open AlexCSDev/PatreonDownloader on GitHub")
                        .clicked()
                    {
                        *open_github = true;
                    }
                    Frame::NONE
                        .fill(if installed {
                            Color32::from_rgba_unmultiplied(90, 170, 110, 36)
                        } else {
                            Color32::from_white_alpha(16)
                        })
                        .corner_radius(999.0)
                        .inner_margin(Margin::symmetric(11, 5))
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(
                                RichText::new(if installed {
                                    "Installed"
                                } else {
                                    "Not installed"
                                })
                                .size(11.0)
                                .strong()
                                .color(if installed {
                                    Color32::from_rgb(135, 214, 154)
                                } else {
                                    Color32::from_white_alpha(190)
                                }),
                            ));
                        });
                });
            });
        });
}

fn refresh_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().circle_filled(
            rect.center(),
            17.0,
            if ui.visuals().dark_mode {
                Color32::from_rgb(30, 30, 30)
            } else {
                Color32::from_rgb(241, 241, 241)
            },
        );
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let center = rect.center();
    let radius = 7.0;
    let start = 300_f32.to_radians();
    let end = 600_f32.to_radians();
    let segments = 36;
    let mut arc = Vec::with_capacity(segments + 1);
    for index in 0..=segments {
        let angle = start + (end - start) * index as f32 / segments as f32;
        arc.push(center + Vec2::new(angle.cos(), angle.sin()) * radius);
    }
    ui.painter().add(Shape::line(arc, Stroke::new(1.6, color)));
    let direction = Vec2::new(-end.sin(), end.cos());
    let end_point = center + Vec2::new(end.cos(), end.sin()) * radius;
    let perpendicular = Vec2::new(-direction.y, direction.x);
    ui.painter().add(Shape::convex_polygon(
        vec![
            end_point + direction * 4.6,
            end_point + perpendicular * 3.1,
            end_point - perpendicular * 3.1,
        ],
        color,
        Stroke::NONE,
    ));
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn plus_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(30.0, 30.0), Sense::click());
    let hovered = response.hovered();
    let dark = ui.visuals().dark_mode;
    if hovered {
        ui.painter().circle_filled(
            rect.center(),
            15.0,
            if dark {
                Color32::from_rgb(30, 30, 30)
            } else {
                Color32::from_rgb(241, 241, 241)
            },
        );
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let center = rect.center();
    let stroke = Stroke::new(1.5, color);
    ui.painter().line_segment(
        [center + Vec2::new(-6.0, 0.0), center + Vec2::new(6.0, 0.0)],
        stroke,
    );
    ui.painter().line_segment(
        [center + Vec2::new(0.0, -6.0), center + Vec2::new(0.0, 6.0)],
        stroke,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn github_button(ui: &mut Ui, mark: &egui::TextureHandle) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(30.0, 30.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().circle_filled(
            rect.center(),
            15.0,
            if ui.visuals().dark_mode {
                Color32::from_white_alpha(20)
            } else {
                Color32::from_black_alpha(16)
            },
        );
    }
    let tint = if hovered {
        Color32::WHITE
    } else {
        Color32::from_white_alpha(190)
    };
    let destination = Rect::from_center_size(rect.center(), Vec2::splat(15.0));
    egui::Image::from_texture(mark)
        .tint(tint)
        .paint_at(ui, destination);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn cog_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().circle_filled(
            rect.center(),
            13.0,
            if ui.visuals().dark_mode {
                Color32::from_rgb(46, 46, 46)
            } else {
                Color32::from_rgb(226, 226, 226)
            },
        );
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let center = rect.center();
    ui.painter()
        .circle_stroke(center, 5.2, Stroke::new(1.4, color));
    ui.painter()
        .circle_stroke(center, 2.0, Stroke::new(1.2, color));
    for index in 0..8 {
        let angle = index as f32 * std::f32::consts::TAU / 8.0;
        let direction = Vec2::new(angle.cos(), angle.sin());
        ui.painter().line_segment(
            [center + direction * 6.4, center + direction * 8.6],
            Stroke::new(1.4, color),
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn settings_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::click());
    let hovered = response.hovered();
    let background = if ui.visuals().dark_mode {
        Color32::from_rgb(30, 30, 30)
    } else {
        Color32::from_rgb(241, 241, 241)
    };
    if hovered {
        ui.painter().circle_filled(rect.center(), 17.0, background);
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let center = rect.center();
    for (offset, knob) in [(-6.0, 2.5), (0.0, -2.5), (6.0, 1.0)] {
        ui.painter().line_segment(
            [
                Pos2::new(center.x - 7.0, center.y + offset),
                Pos2::new(center.x + 7.0, center.y + offset),
            ],
            Stroke::new(1.3, color),
        );
        ui.painter()
            .circle_filled(Pos2::new(center.x + knob, center.y + offset), 2.3, color);
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

#[derive(Clone, Copy)]
enum PlayerButton {
    Play,
    Pause,
    Volume,
    Muted,
    Captions,
    Theater,
    Fullscreen,
    ExitFullscreen,
}

fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    if total >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total % 3600) / 60,
            total % 60
        )
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

fn overlay_button(
    ui: &Ui,
    rect: Rect,
    id_salt: &str,
    icon: PlayerButton,
    alpha: f32,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(id_salt), Sense::click());
    let hovered = response.hovered();
    if hovered || active {
        ui.painter().circle_filled(
            rect.center(),
            rect.width() * 0.5,
            Color32::from_white_alpha(((if active { 36.0 } else { 22.0 }) * alpha) as u8),
        );
    }
    let color =
        Color32::from_white_alpha(((if hovered || active { 245.0 } else { 190.0 }) * alpha) as u8);
    paint_player_icon(ui.painter(), rect.center(), icon, color);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(tooltip)
}

fn paint_player_icon(painter: &egui::Painter, center: Pos2, icon: PlayerButton, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    match icon {
        PlayerButton::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(-4.5, -7.0),
                    center + Vec2::new(7.0, 0.0),
                    center + Vec2::new(-4.5, 7.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        PlayerButton::Pause => {
            for offset in [-4.0, 4.0] {
                painter.rect_filled(
                    Rect::from_center_size(center + Vec2::new(offset, 0.0), Vec2::new(3.2, 14.0)),
                    1.0,
                    color,
                );
            }
        }
        PlayerButton::Volume | PlayerButton::Muted => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(-9.0, -3.0),
                    center + Vec2::new(-4.0, -3.0),
                    center + Vec2::new(1.5, -7.5),
                    center + Vec2::new(1.5, 7.5),
                    center + Vec2::new(-4.0, 3.0),
                    center + Vec2::new(-9.0, 3.0),
                ],
                color,
                Stroke::NONE,
            ));
            if matches!(icon, PlayerButton::Muted) {
                painter.line_segment(
                    [center + Vec2::new(5.0, -4.0), center + Vec2::new(11.0, 4.0)],
                    stroke,
                );
                painter.line_segment(
                    [center + Vec2::new(11.0, -4.0), center + Vec2::new(5.0, 4.0)],
                    stroke,
                );
            } else {
                for radius in [5.0_f32, 8.0] {
                    for step in 0..5 {
                        let start = -0.7 + 1.4 * (step as f32 / 5.0);
                        let end = -0.7 + 1.4 * ((step + 1) as f32 / 5.0);
                        painter.line_segment(
                            [
                                center
                                    + Vec2::new(1.5 + radius * start.cos(), radius * start.sin()),
                                center + Vec2::new(1.5 + radius * end.cos(), radius * end.sin()),
                            ],
                            Stroke::new(1.3, color),
                        );
                    }
                }
            }
        }
        PlayerButton::Captions => {
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "CC",
                FontId::proportional(12.0),
                color,
            );
        }
        PlayerButton::Theater => {
            let screen = Rect::from_center_size(center, Vec2::new(19.0, 12.0));
            painter.rect_stroke(screen, 2.0, stroke, StrokeKind::Middle);
            painter.line_segment(
                [
                    Pos2::new(screen.left() + 4.0, screen.bottom() - 3.0),
                    Pos2::new(screen.right() - 4.0, screen.bottom() - 3.0),
                ],
                Stroke::new(1.2, color),
            );
        }
        PlayerButton::Fullscreen => {
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + Vec2::new(sx * 7.5, sy * 7.5);
                painter.line_segment([corner, corner - Vec2::new(sx * 5.0, 0.0)], stroke);
                painter.line_segment([corner, corner - Vec2::new(0.0, sy * 5.0)], stroke);
            }
        }
        PlayerButton::ExitFullscreen => {
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + Vec2::new(sx * 3.0, sy * 3.0);
                painter.line_segment([corner, corner + Vec2::new(sx * 5.5, 0.0)], stroke);
                painter.line_segment([corner, corner + Vec2::new(0.0, sy * 5.5)], stroke);
            }
        }
    }
}

fn bookmark_button(ui: &mut Ui, bookmarked: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let hovered = response.hovered();
    if hovered || bookmarked {
        let background = if bookmarked {
            Color32::from_rgba_unmultiplied(
                ui.visuals().hyperlink_color.r(),
                ui.visuals().hyperlink_color.g(),
                ui.visuals().hyperlink_color.b(),
                28,
            )
        } else if ui.visuals().dark_mode {
            Color32::from_rgb(42, 42, 42)
        } else {
            Color32::from_rgb(228, 228, 228)
        };
        ui.painter().circle_filled(rect.center(), 17.0, background);
    }
    let color = if bookmarked {
        ui.visuals().hyperlink_color
    } else if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    paint_bookmark_glyph(ui.painter(), rect.center(), color, bookmarked);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(if bookmarked {
        "Remove from saved videos"
    } else {
        "Save this video for later"
    })
}

fn paint_bookmark_glyph(painter: &egui::Painter, center: Pos2, color: Color32, filled: bool) {
    let left = center.x - 4.5;
    let right = center.x + 4.5;
    let top = center.y - 7.0;
    let bottom = center.y + 7.0;
    let notch = center.y + 3.0;
    if filled {
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(left, top),
                Pos2::new(center.x, top),
                Pos2::new(center.x, notch),
                Pos2::new(left, bottom),
            ],
            color,
            Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(center.x, top),
                Pos2::new(right, top),
                Pos2::new(right, bottom),
                Pos2::new(center.x, notch),
            ],
            color,
            Stroke::NONE,
        ));
    } else {
        let stroke = Stroke::new(1.5, color);
        painter.line_segment([Pos2::new(left, top), Pos2::new(left, bottom)], stroke);
        painter.line_segment([Pos2::new(right, top), Pos2::new(right, bottom)], stroke);
        painter.line_segment([Pos2::new(left, top), Pos2::new(right, top)], stroke);
        painter.line_segment(
            [Pos2::new(left, bottom), Pos2::new(center.x, notch)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(right, bottom), Pos2::new(center.x, notch)],
            stroke,
        );
    }
}

fn sign_out_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(112.0, 30.0), Sense::click());
    let hovered = response.hovered();
    let fill = if hovered {
        Color32::from_rgb(239, 68, 68)
    } else {
        Color32::from_rgb(220, 38, 38)
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    let color = Color32::WHITE;
    let icon = Pos2::new(rect.left() + 16.0, rect.center().y);
    let stroke = Stroke::new(2.0, color);
    ui.painter().line_segment(
        [icon + Vec2::new(-3.5, -3.5), icon + Vec2::new(3.5, 3.5)],
        stroke,
    );
    ui.painter().line_segment(
        [icon + Vec2::new(3.5, -3.5), icon + Vec2::new(-3.5, 3.5)],
        stroke,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 30.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Sign Out",
        FontId::proportional(13.0),
        color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text("Remove the saved Patreon session")
}

fn signed_in_badge(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(120.0, 30.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 8.0, Color32::from_rgb(34, 197, 94));
    let check = Pos2::new(rect.left() + 15.0, rect.center().y);
    let stroke = Stroke::new(2.4, Color32::BLACK);
    ui.painter()
        .line_segment([check, check + Vec2::new(4.0, 5.0)], stroke);
    ui.painter().line_segment(
        [check + Vec2::new(4.0, 5.0), check + Vec2::new(12.0, -5.0)],
        stroke,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 34.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Signed In!",
        FontId::proportional(13.0),
        Color32::BLACK,
    );
    response.on_hover_text("Patreon session saved")
}

fn modal_close_button(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().circle_filled(
            rect.center(),
            13.0,
            if ui.visuals().dark_mode {
                Color32::from_rgb(42, 42, 42)
            } else {
                Color32::from_rgb(230, 230, 230)
            },
        );
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let center = rect.center();
    let stroke = Stroke::new(1.5, color);
    ui.painter().line_segment(
        [
            Pos2::new(center.x - 4.5, center.y - 4.5),
            Pos2::new(center.x + 4.5, center.y + 4.5),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            Pos2::new(center.x + 4.5, center.y - 4.5),
            Pos2::new(center.x - 4.5, center.y + 4.5),
        ],
        stroke,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn theme_button(ui: &mut Ui, dark: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::click());
    let hovered = response.hovered();
    let hover_background = if dark {
        Color32::from_rgb(30, 30, 30)
    } else {
        Color32::from_rgb(241, 241, 241)
    };
    if hovered {
        ui.painter()
            .circle_filled(rect.center(), 17.0, hover_background);
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let center = rect.center();
    if dark {
        // Sun: the action switches to light mode.
        ui.painter()
            .circle_stroke(center, 5.0, Stroke::new(1.4, color));
        for index in 0..8 {
            let angle = index as f32 * std::f32::consts::TAU / 8.0;
            let direction = Vec2::new(angle.cos(), angle.sin());
            ui.painter().line_segment(
                [center + direction * 8.0, center + direction * 11.0],
                Stroke::new(1.4, color),
            );
        }
    } else {
        // Crescent: the action switches to dark mode.
        let background = if hovered {
            hover_background
        } else {
            ui.visuals().panel_fill
        };
        ui.painter().circle_filled(center, 7.5, color);
        ui.painter()
            .circle_filled(center + Vec2::new(3.2, -2.2), 7.0, background);
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

#[derive(Clone, Copy)]
enum TitleButton {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn window_button(ui: &mut Ui, rect: Rect, button: TitleButton, id_salt: &str) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(id_salt), Sense::click());
    let hovered = response.hovered();
    if hovered {
        let background = if ui.visuals().dark_mode {
            Color32::from_white_alpha(16)
        } else {
            Color32::from_black_alpha(14)
        };
        ui.painter().rect_filled(rect, 0.0, background);
    }
    let color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let stroke = Stroke::new(1.4, color);
    let center = rect.center();
    match button {
        TitleButton::Minimize => {
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 5.0, center.y),
                    Pos2::new(center.x + 5.0, center.y),
                ],
                stroke,
            );
        }
        TitleButton::Maximize => {
            ui.painter().rect_stroke(
                Rect::from_center_size(center, Vec2::new(10.0, 10.0)),
                0.0,
                stroke,
                StrokeKind::Inside,
            );
        }
        TitleButton::Restore => {
            let back = Rect::from_center_size(center + Vec2::new(2.0, 2.0), Vec2::new(8.0, 8.0));
            let front = Rect::from_center_size(center + Vec2::new(-2.0, -2.0), Vec2::new(8.0, 8.0));
            ui.painter()
                .rect_stroke(back, 0.0, stroke, StrokeKind::Inside);
            ui.painter()
                .rect_stroke(front, 0.0, stroke, StrokeKind::Inside);
        }
        TitleButton::Close => {
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 4.5, center.y - 4.5),
                    Pos2::new(center.x + 4.5, center.y + 4.5),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    Pos2::new(center.x + 4.5, center.y - 4.5),
                    Pos2::new(center.x - 4.5, center.y + 4.5),
                ],
                stroke,
            );
        }
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn filter_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout_no_wrap(label.to_owned(), FontId::proportional(13.0), Color32::WHITE)
    });
    let text_size = galley.size();
    let width = text_size.x + 22.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = response.hovered();
    let dark = ui.visuals().dark_mode;
    let background = if selected {
        if dark {
            Color32::from_rgb(58, 58, 58)
        } else {
            Color32::from_rgb(218, 218, 218)
        }
    } else if hovered {
        if dark {
            Color32::from_rgb(38, 38, 38)
        } else {
            Color32::from_rgb(236, 236, 236)
        }
    } else {
        Color32::TRANSPARENT
    };
    if background != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 16.0, background);
    }
    let text_color = if selected || hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    ui.painter().galley_with_override_text_color(
        Pos2::new(rect.left() + 11.0, rect.center().y - text_size.y * 0.5),
        galley,
        text_color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn nav_tab(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    avatar: Option<&ImageSource>,
) -> egui::Response {
    let avatar_space = if avatar.is_some() { 25.0 } else { 0.0 };
    let galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout_no_wrap(label.to_owned(), FontId::proportional(13.5), Color32::WHITE)
    });
    let text_size = galley.size();
    let width = text_size.x + avatar_space + 26.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    let hovered = response.hovered();
    let dark = ui.visuals().dark_mode;
    let background = if selected {
        if dark {
            Color32::from_rgb(58, 58, 58)
        } else {
            Color32::from_rgb(218, 218, 218)
        }
    } else if hovered {
        if dark {
            Color32::from_rgb(38, 38, 38)
        } else {
            Color32::from_rgb(236, 236, 236)
        }
    } else {
        Color32::TRANSPARENT
    };
    if background != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 15.0, background);
    }

    let text_color = if selected || hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let mut x = rect.left() + 13.0;
    if let Some(source) = avatar {
        let avatar_rect =
            Rect::from_center_size(Pos2::new(x + 9.0, rect.center().y), Vec2::new(18.0, 18.0));
        ui.painter().circle_filled(
            avatar_rect.center(),
            9.0,
            ui.visuals().widgets.inactive.bg_fill,
        );
        egui::Image::new(source.uri())
            .fit_to_exact_size(Vec2::new(18.0, 18.0))
            .corner_radius(9.0)
            .paint_at(ui, avatar_rect);
        x += 25.0;
    }
    ui.painter().galley_with_override_text_color(
        Pos2::new(x, rect.center().y - text_size.y * 0.5),
        galley,
        text_color,
    );

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn paint_image(ui: &Ui, rect: Rect, source: &ImageSource, radius: f32) {
    egui::Image::new(source.uri())
        .fit_to_exact_size(rect.size())
        .corner_radius(radius)
        .paint_at(ui, rect);
}

fn paint_banner(ui: &Ui, rect: Rect, channel: &Channel, radius: f32) {
    ui.painter()
        .rect_filled(rect, radius, fallback_color(&channel.id));
    if let Some(fill) = &channel.banner_fill {
        paint_image(ui, rect, fill, radius);
    }
    if let Some(source) = &channel.banner {
        let (source_width, source_height) = channel.banner_size.unwrap_or((16, 9));
        let source_width = source_width.max(1) as f32;
        let source_height = source_height.max(1) as f32;
        let scale = (rect.width() / source_width).min(rect.height() / source_height);
        let size = Vec2::new(
            (source_width * scale).max(1.0),
            (source_height * scale).max(1.0),
        );
        let destination = Rect::from_center_size(rect.center(), size);
        paint_image(ui, destination, source, radius.min(size.y * 0.5));
    }
}

fn paint_avatar(ui: &Ui, rect: Rect, channel: &Channel) {
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        rect.width() / 2.0,
        Color32::from_rgb(55, 55, 55),
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        channel
            .name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
        FontId::proportional(rect.width() * 0.4),
        Color32::WHITE,
    );
    if let Some(avatar) = &channel.avatar {
        paint_image(ui, rect, avatar, rect.width() / 2.0);
    }
}

fn paint_pill(painter: &egui::Painter, min: Pos2, text: &str) -> f32 {
    let width = text.chars().count() as f32 * 6.7 + 20.0;
    let rect = Rect::from_min_size(min, Vec2::new(width, 26.0));
    painter.rect_filled(rect, 13.0, Color32::from_white_alpha(26));
    painter.rect_stroke(
        rect,
        13.0,
        Stroke::new(1.0, Color32::from_white_alpha(18)),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.0),
        Color32::from_white_alpha(226),
    );
    width
}

fn chip(ui: &mut Ui, text: &str) {
    Frame::NONE
        .fill(ui.visuals().widgets.inactive.bg_fill)
        .corner_radius(999.0)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.add(egui::Label::new(
                RichText::new(text)
                    .size(10.5)
                    .strong()
                    .color(ui.visuals().weak_text_color()),
            ));
        });
}

fn format_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}K", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

fn date_label(iso: &str) -> String {
    if iso.len() >= 10 {
        iso[..10].to_owned()
    } else {
        iso.to_owned()
    }
}

fn first_paragraph(text: &str) -> String {
    text.split("\n\n")
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn fallback_color(id: &str) -> Color32 {
    let mut hash: u32 = 0;
    for byte in id.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    match hash % 4 {
        0 => Color32::from_rgb(32, 32, 32),
        1 => Color32::from_rgb(24, 24, 24),
        2 => Color32::from_rgb(38, 38, 38),
        _ => Color32::from_rgb(20, 20, 20),
    }
}

fn paint_badge(painter: &egui::Painter, rect: Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let width = text.chars().count() as f32 * 6.6 + 14.0;
    let height = 20.0;
    let badge = Rect::from_min_size(
        Pos2::new(rect.right() - width - 8.0, rect.bottom() - height - 8.0),
        Vec2::new(width, height),
    );
    painter.rect_filled(badge, 5.0, Color32::from_black_alpha(220));
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.0),
        Color32::WHITE,
    );
}

fn paint_episode(painter: &egui::Painter, rect: Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let width = text.chars().count() as f32 * 7.0 + 14.0;
    let badge = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
        Vec2::new(width, 21.0),
    );
    painter.rect_filled(badge, 5.0, Color32::from_black_alpha(205));
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(10.5),
        Color32::WHITE,
    );
}

fn paint_thumb(ui: &Ui, rect: Rect, post: &Post, channel: Option<&Channel>) {
    if post.kind == PostKind::Text {
        paint_text_thumb(ui, rect, post, channel, 12.0);
    } else {
        let painter = ui.painter();
        painter.rect_filled(rect, 12.0, fallback_color(&post.id));
        if let Some(source) = &post.thumb {
            paint_image(ui, rect, source, 12.0);
        }
    }
    paint_episode(ui.painter(), rect, &post.episode_label);
    paint_badge(ui.painter(), rect, &post.badge());
}

fn paint_mini_thumb(ui: &Ui, rect: Rect, post: &Post, channel: Option<&Channel>) {
    if post.kind == PostKind::Text {
        paint_text_thumb(ui, rect, post, channel, 8.0);
    } else {
        ui.painter()
            .rect_filled(rect, 8.0, fallback_color(&post.id));
        if let Some(source) = &post.thumb {
            paint_image(ui, rect, source, 8.0);
        }
    }
}

fn paint_text_thumb(ui: &Ui, rect: Rect, post: &Post, channel: Option<&Channel>, radius: f32) {
    let painter = ui.painter_at(rect.shrink(0.5));
    let dark = ui.visuals().dark_mode;
    let background = if dark {
        Color32::from_rgb(15, 15, 15)
    } else {
        Color32::from_rgb(246, 246, 246)
    };
    painter.rect_filled(rect, radius, background);

    let line = if dark {
        Color32::from_white_alpha(8)
    } else {
        Color32::from_black_alpha(10)
    };
    let soft = if dark {
        Color32::from_white_alpha(11)
    } else {
        Color32::from_black_alpha(13)
    };
    let strong = if dark {
        Color32::from_white_alpha(90)
    } else {
        Color32::from_black_alpha(90)
    };
    let text_primary = if dark {
        Color32::WHITE
    } else {
        Color32::from_rgb(20, 20, 20)
    };
    let text_soft = if dark {
        Color32::from_white_alpha(205)
    } else {
        Color32::from_black_alpha(190)
    };
    let text_faint = if dark {
        Color32::from_white_alpha(135)
    } else {
        Color32::from_black_alpha(140)
    };

    let grid = (rect.width() / 10.0).clamp(22.0, 40.0);
    let mut x = rect.left();
    while x <= rect.right() {
        painter.line_segment(
            [
                Pos2::new(x, rect.top() + 2.0),
                Pos2::new(x, rect.bottom() - 2.0),
            ],
            Stroke::new(1.0, line),
        );
        x += grid;
    }
    let mut y = rect.top();
    while y <= rect.bottom() {
        painter.line_segment(
            [
                Pos2::new(rect.left() + 2.0, y),
                Pos2::new(rect.right() - 2.0, y),
            ],
            Stroke::new(1.0, line),
        );
        y += grid;
    }

    let ring_center = Pos2::new(
        rect.left() + rect.width() * 0.18,
        rect.center().y + rect.height() * 0.08,
    );
    for index in 1..=4 {
        painter.circle_stroke(
            ring_center,
            rect.height() * (0.12 + index as f32 * 0.13),
            Stroke::new(1.0, soft),
        );
    }
    painter.line_segment(
        [
            Pos2::new(rect.left() - 12.0, rect.bottom() + 4.0),
            Pos2::new(rect.left() + rect.width() * 0.9, rect.top() - 4.0),
        ],
        Stroke::new(1.0, soft),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left() - 4.0, rect.bottom() + 18.0),
            Pos2::new(rect.left() + rect.width() * 0.96, rect.top() + 8.0),
        ],
        Stroke::new(1.0, line),
    );

    let star_center = Pos2::new(
        rect.right() - rect.width() * 0.18,
        rect.top() + rect.height() * 0.34,
    );
    let outer = (rect.height() * 0.22).clamp(10.0, 38.0);
    let mut points = Vec::with_capacity(16);
    for index in 0..16 {
        let point_radius = if index % 2 == 0 { outer } else { outer * 0.42 };
        let angle = -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::PI / 8.0;
        points.push(star_center + Vec2::new(angle.cos(), angle.sin()) * point_radius);
    }
    painter.add(Shape::closed_line(points, Stroke::new(1.0, strong)));

    let pad = (rect.width() * 0.055).clamp(9.0, 24.0);
    let label = channel
        .map(|channel| format!("{} / ARCHIVE", channel.name.to_uppercase()))
        .unwrap_or_else(|| "SESHAT ARCHIVE".to_owned());
    let text_width = (rect.width() * 0.66).max(60.0);
    let small = rect.height() < 105.0;

    if small {
        let galley = ui.ctx().fonts_mut(|fonts| {
            fonts.layout(
                truncate(&post.title, 30),
                FontId::proportional(9.5),
                text_soft,
                (rect.width() - pad * 2.0).max(40.0),
            )
        });
        ui.painter().galley_with_override_text_color(
            Pos2::new(rect.left() + pad, rect.bottom() - pad - galley.size().y),
            galley,
            text_soft,
        );
        return;
    }

    let label_galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout(
            truncate(&label, 44),
            FontId::proportional(8.5),
            text_faint,
            text_width,
        )
    });
    painter.galley_with_override_text_color(
        Pos2::new(rect.left() + pad, rect.top() + pad),
        label_galley.clone(),
        text_faint,
    );

    let title_galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout(
            truncate(&post.title, 70),
            FontId::proportional((rect.width() * 0.075).clamp(14.0, 24.0)),
            text_primary,
            text_width,
        )
    });
    let excerpt_text = {
        let paragraph = first_paragraph(&post.description);
        if paragraph.is_empty() {
            post.title.clone()
        } else {
            paragraph
        }
    };
    let excerpt_chars = if rect.height() > 150.0 { 110 } else { 70 };
    let excerpt_galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout(
            truncate(&excerpt_text, excerpt_chars),
            FontId::proportional(10.5),
            text_soft,
            text_width,
        )
    });
    let footer_galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout(
            "S E S H A T   A R C H I V E".to_owned(),
            FontId::proportional(7.5),
            text_faint,
            text_width,
        )
    });

    let gap = 6.0;
    let title_h = title_galley.size().y;
    let excerpt_h = excerpt_galley.size().y;
    let footer_h = footer_galley.size().y;
    let space = rect.height() - pad * 2.0 - label_galley.size().y - gap;
    let mut bottom = rect.bottom() - pad;
    let fit_all = title_h + excerpt_h + footer_h + gap * 2.0 <= space;
    if fit_all {
        painter.galley_with_override_text_color(
            Pos2::new(rect.left() + pad, bottom - footer_h),
            footer_galley,
            text_faint,
        );
        bottom -= footer_h + gap;
        painter.galley_with_override_text_color(
            Pos2::new(rect.left() + pad, bottom - excerpt_h),
            excerpt_galley,
            text_soft,
        );
        bottom -= excerpt_h + gap;
    } else if title_h + excerpt_h <= space {
        painter.galley_with_override_text_color(
            Pos2::new(rect.left() + pad, bottom - excerpt_h),
            excerpt_galley,
            text_soft,
        );
        bottom -= excerpt_h + gap;
    }
    let title_pos = Pos2::new(rect.left() + pad, bottom - title_h);
    if title_pos.y > rect.top() + pad + label_galley.size().y {
        painter.galley_with_override_text_color(title_pos, title_galley, text_primary);
    } else {
        painter.galley_with_override_text_color(
            Pos2::new(
                rect.left() + pad,
                rect.bottom() - pad - title_galley.size().y,
            ),
            title_galley,
            text_primary,
        );
    }
}

/* --------------------------------------------------------------------------
Cards
-------------------------------------------------------------------------- */

#[derive(Default)]
struct CardAction {
    open: bool,
    bookmark: bool,
}

#[derive(Default)]
struct SideAction {
    open: bool,
    remove: bool,
}

fn post_card(
    ui: &mut Ui,
    post: &Post,
    channel: Option<&Channel>,
    width: f32,
    progress: Option<f32>,
    bookmarked: bool,
) -> CardAction {
    let image_height = (width * 9.0 / 16.0).round();
    let height = image_height + 67.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min))
            .id_salt(("post-card", post.id.as_str())),
    );
    child.set_width(width);
    child.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
    child
        .painter()
        .rect_filled(rect, 14.0, child.visuals().faint_bg_color);

    let (thumb_rect, _) = child.allocate_exact_size(Vec2::new(width, image_height), Sense::hover());
    paint_thumb(&child, thumb_rect, post, channel);

    let accent = ui.visuals().hyperlink_color;
    let bookmark_rect = Rect::from_center_size(
        Pos2::new(thumb_rect.right() - 22.0, thumb_rect.top() + 22.0),
        Vec2::splat(34.0),
    );
    let bookmark_response = if post.has_video() {
        let response = ui
            .interact(
                bookmark_rect,
                ui.scope_id().with(("bookmark", post.id.as_str())),
                Sense::click(),
            )
            .on_hover_text(if bookmarked {
                "Remove from saved videos"
            } else {
                "Save for later"
            });
        let hovered = response.hovered();
        let background = if bookmarked {
            accent
        } else if hovered {
            Color32::from_black_alpha(170)
        } else {
            Color32::from_black_alpha(105)
        };
        ui.painter()
            .circle_filled(bookmark_rect.center(), 15.0, background);
        let icon_color = if bookmarked {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        paint_bookmark_glyph(
            ui.painter(),
            bookmark_rect.center() + Vec2::new(0.0, 1.0),
            icon_color,
            bookmarked,
        );
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        Some(response)
    } else {
        None
    };

    if let Some(fraction) = progress {
        let track = Rect::from_min_max(
            Pos2::new(thumb_rect.left() + 12.0, thumb_rect.bottom() - 6.0),
            Pos2::new(thumb_rect.right() - 12.0, thumb_rect.bottom() - 2.0),
        );
        ui.painter()
            .rect_filled(track, 2.0, Color32::from_black_alpha(110));
        let filled = Rect::from_min_max(
            track.min,
            Pos2::new(
                track.left() + track.width() * fraction.clamp(0.0, 1.0),
                track.max.y,
            ),
        );
        ui.painter().rect_filled(filled, 2.0, accent);
    }

    child.add_space(8.0);
    child.allocate_ui_with_layout(
        Vec2::new(width, 51.0),
        Layout::left_to_right(Align::Min),
        |ui| {
            if let Some(channel) = channel {
                let (avatar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(32.0, 32.0), Sense::hover());
                paint_avatar(ui, avatar_rect, channel);
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.set_max_width(width - 54.0);
                ui.add(egui::Label::new(RichText::new(&post.title).size(14.0).strong()).wrap());
                let meta = if let Some(channel) = channel {
                    format!("{}  |  {}", channel.name, date_label(&post.published_at))
                } else {
                    date_label(&post.published_at)
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(meta)
                            .size(11.5)
                            .color(ui.visuals().weak_text_color()),
                    )
                    .truncate(),
                );
            });
        },
    );

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            rect,
            14.0,
            Stroke::new(1.5, ui.visuals().hyperlink_color),
            StrokeKind::Inside,
        );
    }
    let bookmark_clicked = bookmark_response
        .as_ref()
        .is_some_and(|response| response.clicked());
    CardAction {
        open: response.clicked() && !bookmark_clicked,
        bookmark: bookmark_clicked,
    }
}

fn channel_card(ui: &mut Ui, channel: &Channel, latest: &[&Post], width: f32) -> bool {
    let height = 330.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 15.0, ui.visuals().faint_bg_color);
    painter.rect_stroke(
        rect,
        15.0,
        Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        StrokeKind::Inside,
    );

    let banner = Rect::from_min_size(rect.min, Vec2::new(width, 104.0));
    painter.rect_filled(banner, 15.0, fallback_color(&channel.id));
    let banner_painter = ui.painter_at(banner);
    if channel.banner.is_some() {
        paint_banner(ui, banner, channel, 15.0);
        banner_painter.rect_filled(banner, 15.0, Color32::from_black_alpha(70));
    } else {
        banner_painter.circle_filled(
            Pos2::new(banner.right() - 60.0, banner.top() + 10.0),
            100.0,
            Color32::from_white_alpha(18),
        );
    }

    let avatar_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 54.0, banner.bottom() - 2.0),
        Vec2::new(66.0, 66.0),
    );
    paint_avatar(ui, avatar_rect, channel);

    let text_x = rect.left() + 98.0;
    ui.painter().text(
        Pos2::new(text_x, banner.bottom() + 14.0),
        Align2::LEFT_TOP,
        &channel.name,
        FontId::proportional(20.0),
        ui.visuals().text_color(),
    );
    ui.painter().text(
        Pos2::new(text_x, banner.bottom() + 40.0),
        Align2::LEFT_TOP,
        &channel.handle,
        FontId::proportional(11.5),
        ui.visuals().weak_text_color(),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 18.0, banner.bottom() + 76.0),
        Align2::LEFT_TOP,
        format!(
            "{} videos · {} posts · {} patrons",
            channel.video_count,
            channel.post_count,
            format_count(channel.patron_count)
        ),
        FontId::proportional(12.0),
        ui.visuals().weak_text_color(),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 18.0, banner.bottom() + 97.0),
        Align2::LEFT_TOP,
        &channel.tagline,
        FontId::proportional(12.5),
        ui.visuals().weak_text_color(),
    );

    if !latest.is_empty() {
        let thumb_width = (width - 36.0 - 15.0) / 4.0;
        let thumb_height = thumb_width * 9.0 / 16.0;
        let top = rect.bottom() - thumb_height - 42.0;
        for (index, post) in latest.iter().take(4).enumerate() {
            let thumb = Rect::from_min_size(
                Pos2::new(rect.left() + 18.0 + index as f32 * (thumb_width + 5.0), top),
                Vec2::new(thumb_width, thumb_height),
            );
            paint_mini_thumb(ui, thumb, post, Some(channel));
        }
    }

    ui.painter().text(
        Pos2::new(rect.left() + 18.0, rect.bottom() - 20.0),
        Align2::LEFT_TOP,
        "Open channel",
        FontId::proportional(11.5),
        ui.visuals().weak_text_color(),
    );
    ui.painter().text(
        Pos2::new(rect.right() - 24.0, rect.bottom() - 23.0),
        Align2::RIGHT_TOP,
        ">",
        FontId::proportional(16.0),
        ui.visuals().weak_text_color(),
    );

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            rect,
            15.0,
            Stroke::new(1.2, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn side_card(
    ui: &mut Ui,
    post: &Post,
    channel: Option<&Channel>,
    width: f32,
    progress: Option<f32>,
    removable: bool,
) -> SideAction {
    let height = 82.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 10.0, ui.visuals().faint_bg_color);

    let thumb_width = (width * 0.36).clamp(104.0, 136.0);
    let thumb_height = (thumb_width * 72.0 / 136.0).round();
    let thumb_rect = Rect::from_min_size(
        rect.min + Vec2::new(5.0, (height - thumb_height) * 0.5),
        Vec2::new(thumb_width, thumb_height),
    );
    paint_thumb(ui, thumb_rect, post, channel);
    if let Some(fraction) = progress {
        let accent = ui.visuals().hyperlink_color;
        let track = Rect::from_min_max(
            Pos2::new(thumb_rect.left() + 8.0, thumb_rect.bottom() - 6.0),
            Pos2::new(thumb_rect.right() - 8.0, thumb_rect.bottom() - 2.0),
        );
        ui.painter()
            .rect_filled(track, 2.0, Color32::from_black_alpha(110));
        let filled = Rect::from_min_max(
            track.min,
            Pos2::new(
                track.left() + track.width() * fraction.clamp(0.0, 1.0),
                track.max.y,
            ),
        );
        ui.painter().rect_filled(filled, 2.0, accent);
    }

    let text_x = thumb_rect.right() + 10.0;
    let text_width = (rect.right() - text_x - 8.0).max(40.0);
    let title_chars = (text_width / 6.2).max(8.0) as usize;
    let name_chars = (text_width / 5.7).max(8.0) as usize;
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 10.0),
        Align2::LEFT_TOP,
        truncate(&post.title, title_chars),
        FontId::proportional(13.0),
        ui.visuals().text_color(),
    );
    if let Some(channel) = channel {
        ui.painter().text(
            Pos2::new(text_x, rect.top() + 33.0),
            Align2::LEFT_TOP,
            truncate(&channel.name, name_chars),
            FontId::proportional(11.0),
            ui.visuals().weak_text_color(),
        );
    }
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 51.0),
        Align2::LEFT_TOP,
        date_label(&post.published_at),
        FontId::proportional(10.5),
        ui.visuals().weak_text_color(),
    );

    let mut remove = false;
    if removable && response.hovered() {
        let close_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 17.0, rect.top() + 17.0),
            Vec2::splat(28.0),
        );
        let close_hovered = ui
            .ctx()
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|position| close_rect.contains(position));
        ui.painter()
            .circle_filled(close_rect.center(), 11.0, Color32::from_black_alpha(175));
        let stroke = Stroke::new(1.5, Color32::WHITE);
        let offset = 3.5;
        ui.painter().line_segment(
            [
                close_rect.center() + Vec2::new(-offset, -offset),
                close_rect.center() + Vec2::new(offset, offset),
            ],
            stroke,
        );
        ui.painter().line_segment(
            [
                close_rect.center() + Vec2::new(offset, -offset),
                close_rect.center() + Vec2::new(-offset, offset),
            ],
            stroke,
        );
        if close_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            remove = ui
                .ctx()
                .input(|input| input.pointer.button_clicked(egui::PointerButton::Primary));
        }
    }

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            rect,
            10.0,
            Stroke::new(1.0, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
    SideAction {
        open: response.clicked() && !remove,
        remove,
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut result = text
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect::<String>();
        result.push('…');
        result
    }
}
