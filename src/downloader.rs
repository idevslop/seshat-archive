use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::SystemTime;

use serde_json::Value;

pub const DOWNLOADER_REPO: &str = "https://github.com/AlexCSDev/PatreonDownloader";
pub const FFMPEG_REPO: &str = "https://github.com/FFmpeg-Builds/FFmpeg-Builds";
pub const FFMPEG_SITE: &str = "https://ffmpeg.org";

const USER_AGENT: &str = "SeshatArchive/0.1 (+https://github.com/AlexCSDev/PatreonDownloader)";
const DOWNLOADER_API: &str =
    "https://api.github.com/repos/AlexCSDev/PatreonDownloader/releases/latest";
const FFMPEG_API: &str = "https://api.github.com/repos/FFmpeg-Builds/FFmpeg-Builds/releases/latest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    Mkv,
    H264,
    H265,
}

impl ArchiveFormat {
    pub fn key(self) -> &'static str {
        match self {
            Self::Mkv => "mkv",
            Self::H264 => "h264",
            Self::H265 => "h265",
        }
    }

    pub fn from_key(value: &str) -> Option<Self> {
        match value {
            "mkv" => Some(Self::Mkv),
            "h264" => Some(Self::H264),
            "h265" => Some(Self::H265),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mkv => "MKV",
            Self::H264 => "MP4 - H.264",
            Self::H265 => "MP4 - H.265",
        }
    }

    pub fn target_label(self) -> &'static str {
        match self {
            Self::Mkv => "MKV",
            Self::H264 => "H.264 MP4",
            Self::H265 => "H.265 MP4",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mkv => "mkv",
            Self::H264 | Self::H265 => "mp4",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Mkv => {
                "Lossless remux. Keeps every audio, subtitle, and attachment track, with no re-encoding and no quality loss. Best archival fidelity; some TVs and older apps cannot play MKV."
            }
            Self::H264 => {
                "Widest compatibility. H.264 sources are remuxed without quality loss; other codecs are re-encoded. A good balance for sharing and playback; larger than H.265."
            }
            Self::H265 => {
                "Smaller files at similar quality, but every video is re-encoded, so it is slower and slightly lossy. Older devices and some players do not support H.265."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Downloader,
    Ffmpeg,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Downloader => "PatreonDownloader",
            Self::Ffmpeg => "FFmpeg",
        }
    }
}

pub enum InstallEvent {
    Progress(f32, String),
    Done(Result<PathBuf, String>),
}

pub enum RunEvent {
    Progress(f32, String),
    Done(Result<PathBuf, String>),
}

pub enum UpdateEvent {
    Status(String),
    Done(Result<usize, String>),
}

pub enum ConvertEvent {
    Progress(f32, String),
    Done(Result<usize, String>),
}

pub fn tools_root() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        PathBuf::from(app_data).join("SeshatArchive").join("tools")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools")
    }
}

fn is_executable(path: &Path) -> bool {
    path.is_file()
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| is_executable(candidate))
}

fn find_in_tree(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if path
                .file_name()
                .map(|file_name| file_name.eq_ignore_ascii_case(name))
                .unwrap_or(false)
            {
                return Some(path);
            }
        } else if path.is_dir() {
            if let Some(found) = find_in_tree(&path, name, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn find_downloader() -> Option<PathBuf> {
    find_in_tree(
        &tools_root().join("PatreonDownloader"),
        "PatreonDownloader.App.exe",
        5,
    )
    .or_else(|| find_in_path("PatreonDownloader.App.exe"))
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("FFMPEG_PATH") {
        let path = PathBuf::from(path);
        if is_executable(&path) {
            return Some(path);
        }
    }
    find_in_tree(&tools_root().join("FFmpeg"), "ffmpeg.exe", 6)
        .or_else(|| find_in_path("ffmpeg.exe"))
}

fn windows_no_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

fn github_asset(api: &str, wants: impl Fn(&str) -> bool) -> Result<(String, String), String> {
    let response = ureq::get(api)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|error| format!("Could not contact GitHub: {error}"))?;
    let body = response
        .into_string()
        .map_err(|error| format!("Could not read GitHub response: {error}"))?;
    let value = serde_json::from_str::<Value>(&body)
        .map_err(|error| format!("GitHub returned unreadable release data: {error}"))?;
    let assets = value
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "The latest release has no downloadable files.".to_owned())?;
    let mut fallback = None;
    for asset in assets {
        let name = asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if url.is_empty() || !name.to_lowercase().ends_with(".zip") {
            continue;
        }
        if wants(name) {
            return Ok((name.to_owned(), url.to_owned()));
        }
        fallback.get_or_insert((name.to_owned(), url.to_owned()));
    }
    fallback.ok_or_else(|| "The latest release does not include a Windows ZIP archive.".to_owned())
}

fn download_zip(url: &str, destination: &Path, send: &impl Fn(InstallEvent)) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create download folder: {error}"))?;
    }
    let response = ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|error| format!("Could not download the release: {error}"))?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok());
    let mut reader = response.into_reader();
    let mut file = File::create(destination)
        .map_err(|error| format!("Could not create the download file: {error}"))?;
    let mut buffer = [0_u8; 128 * 1024];
    let mut downloaded = 0_u64;
    let mut reported = 0_u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("Download interrupted: {error}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| format!("Could not write the download file: {error}"))?;
        downloaded += read as u64;
        if downloaded - reported >= 512 * 1024 || read < buffer.len() {
            reported = downloaded;
            let fraction = total
                .map(|total| (downloaded as f32 / total.max(1) as f32).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            send(InstallEvent::Progress(
                fraction,
                format!(
                    "Downloading {:.1} MB...",
                    downloaded as f64 / (1024.0 * 1024.0)
                ),
            ));
        }
    }
    if downloaded == 0 {
        return Err("The downloaded release was empty.".to_owned());
    }
    Ok(())
}

fn extract_zip(zip: &Path, destination: &Path) -> Result<(), String> {
    let pending = destination.with_extension("installing");
    if pending.exists() {
        fs::remove_dir_all(&pending)
            .map_err(|error| format!("Could not clear the previous install: {error}"))?;
    }
    fs::create_dir_all(&pending)
        .map_err(|error| format!("Could not create the tool folder: {error}"))?;
    let mut command = Command::new("tar.exe");
    command.arg("-xf").arg(zip).arg("-C").arg(&pending);
    windows_no_console(&mut command);
    let status = command
        .status()
        .map_err(|error| format!("Could not extract the release: {error}"))?;
    if !status.success() {
        let _ = fs::remove_dir_all(&pending);
        return Err("The release archive could not be extracted.".to_owned());
    }
    if destination.exists() {
        fs::remove_dir_all(destination)
            .map_err(|error| format!("Could not replace the existing tool: {error}"))?;
    }
    fs::rename(&pending, destination)
        .map_err(|error| format!("Could not finish installing the tool: {error}"))?;
    Ok(())
}

fn install_inner(tool: Tool, send: &impl Fn(InstallEvent)) -> Result<PathBuf, String> {
    send(InstallEvent::Progress(
        0.0,
        format!("Looking up the latest {} release...", tool.label()),
    ));
    let (asset_name, url) = match tool {
        Tool::Downloader => github_asset(DOWNLOADER_API, |name| {
            let name = name.to_lowercase();
            name.contains("win") && name.ends_with(".zip")
        })?,
        Tool::Ffmpeg => github_asset(FFMPEG_API, |name| {
            let name = name.to_lowercase();
            name.contains("win64") && name.ends_with("gpl.zip")
        })?,
    };

    let downloads = tools_root().join("downloads");
    let zip_path = downloads.join(&asset_name);
    let _ = fs::remove_file(&zip_path);
    download_zip(&url, &zip_path, send)?;

    send(InstallEvent::Progress(
        1.0,
        "Extracting release...".to_owned(),
    ));
    let destination = tools_root().join(match tool {
        Tool::Downloader => "PatreonDownloader",
        Tool::Ffmpeg => "FFmpeg",
    });
    let extract_result = extract_zip(&zip_path, &destination);
    let _ = fs::remove_file(&zip_path);
    extract_result?;

    let executable = match tool {
        Tool::Downloader => find_in_tree(&destination, "PatreonDownloader.App.exe", 6),
        Tool::Ffmpeg => find_in_tree(&destination, "ffmpeg.exe", 6),
    }
    .ok_or_else(|| {
        format!(
            "{} was installed but its executable was not found.",
            tool.label()
        )
    })?;
    Ok(executable)
}

pub fn start_install(tool: Tool) -> Receiver<InstallEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let sender_for_progress = sender.clone();
        let result = install_inner(tool, &move |event| {
            let _ = sender_for_progress.send(event);
        });
        let _ = sender.send(InstallEvent::Done(result));
    });
    receiver
}

fn tail(bytes: &[u8], limit: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    let mut tail = trimmed.chars().rev().take(limit).collect::<String>();
    tail = tail.chars().rev().collect();
    tail
}

fn page_campaign_name(directory: &Path, depth: usize) -> Option<String> {
    if depth == 0 || !directory.is_dir() {
        return None;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return None;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = page_campaign_name(&path, depth - 1) {
                return Some(name);
            }
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !(name.starts_with("page_") && name.ends_with(".json")) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(included) = value.get("included").and_then(Value::as_array) else {
            continue;
        };
        for item in included {
            if item.get("type").and_then(Value::as_str) != Some("campaign") {
                continue;
            }
            if let Some(name) = item
                .get("attributes")
                .and_then(|attributes| attributes.get("name"))
                .and_then(Value::as_str)
            {
                if !name.trim().is_empty() {
                    return Some(name.trim().to_owned());
                }
            }
        }
    }
    None
}

fn slug_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let mut segments = parsed
        .path_segments()?
        .filter(|segment| !segment.is_empty());
    let first = segments.next()?;
    if matches!(first, "posts" | "m" | "user" | "api") {
        return None;
    }
    Some(first.to_owned())
}

fn safe_folder_name(name: &str) -> String {
    let mut cleaned = name
        .chars()
        .map(|character| {
            if matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            ) {
                ' '
            } else {
                character
            }
        })
        .collect::<String>();
    cleaned = cleaned.trim().trim_matches('.').trim().to_owned();
    if cleaned.chars().count() > 80 {
        cleaned = cleaned.chars().take(80).collect();
        cleaned = cleaned.trim().to_owned();
    }
    if cleaned.is_empty() {
        "Patreon Channel".to_owned()
    } else {
        cleaned
    }
}

fn finalize_import(
    staging: &Path,
    archive: &Path,
    url: &str,
    known_channels: &[(String, String)],
    progress: &Sender<RunEvent>,
) -> Result<PathBuf, String> {
    let mut entries = fs::read_dir(staging)
        .map_err(|error| format!("Could not inspect the download: {error}"))?
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    if entries.is_empty() {
        return Err("PatreonDownloader finished but did not create any files.".to_owned());
    }

    let source = if entries.len() == 1 && entries[0].is_dir() {
        entries.remove(0)
    } else {
        staging.to_path_buf()
    };

    let campaign = page_campaign_name(&source, 3)
        .or_else(|| slug_from_url(url))
        .unwrap_or_else(|| "Patreon Channel".to_owned());
    let known = known_channels
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(&campaign))
        .map(|(id, _)| id.clone());
    let target = archive.join(known.unwrap_or_else(|| safe_folder_name(&campaign)));
    fs::create_dir_all(&target)
        .map_err(|error| format!("Could not create the channel folder: {error}"))?;

    let move_entries = fs::read_dir(&source)
        .map_err(|error| format!("Could not read the downloaded files: {error}"))?
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    let total_bytes = move_entries
        .iter()
        .map(|path| path_bytes(path))
        .sum::<u64>()
        .max(1);
    let mut moved_bytes = 0_u64;
    for path in move_entries {
        let Some(name) = path.file_name() else {
            continue;
        };
        let bytes = path_bytes(&path);
        let destination = target.join(name);
        if destination.exists() {
            if destination.is_dir() {
                let _ = fs::remove_dir_all(&destination);
            } else {
                let _ = fs::remove_file(&destination);
            }
        }
        if fs::rename(&path, &destination).is_err() {
            if path.is_dir() {
                copy_directory(&path, &destination)?;
            } else {
                fs::copy(&path, &destination)
                    .map_err(|error| format!("Could not move downloaded files: {error}"))?;
            }
        }
        moved_bytes += bytes;
        let fraction = (moved_bytes as f32 / total_bytes as f32).clamp(0.0, 1.0);
        let _ = progress.send(RunEvent::Progress(
            0.99 + 0.01 * fraction,
            format!("Finalizing archive... {:.0}%", fraction * 100.0),
        ));
    }

    Ok(target)
}

fn path_bytes(path: &Path) -> u64 {
    let Ok(metadata) = fs::metadata(path) else {
        return 0;
    };
    if metadata.is_file() {
        return metadata.len();
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| path_bytes(&entry.path()))
        .sum()
}

fn clear_staging(path: &Path) {
    for attempt in 0..5 {
        match fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if attempt < 4 => thread::sleep(std::time::Duration::from_millis(200)),
            Err(_) => return,
        }
    }
}

fn copy_directory(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("Could not create {}: {error}", destination.display()))?;
    for entry in fs::read_dir(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?
        .flatten()
    {
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if path.is_dir() {
            copy_directory(&path, &target)?;
        } else {
            fs::copy(&path, &target)
                .map_err(|error| format!("Could not copy {}: {error}", path.display()))?;
        }
    }
    Ok(())
}

pub fn start_download(
    exe: PathBuf,
    url: String,
    archive: PathBuf,
    known_channels: Vec<(String, String)>,
) -> Receiver<RunEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = fs::create_dir_all(&archive);
        let staging = archive.join(".seshat-staging");
        clear_staging(&staging);
        if let Err(error) = fs::create_dir_all(&staging) {
            clear_staging(&staging);
            let _ = sender.send(RunEvent::Done(Err(format!(
                "Could not create the download staging folder: {error}"
            ))));
            return;
        }
        let profile = crate::browser::prepare_downloader_profile(&exe);
        let _hider = profile.as_ref().map(|path| {
            crate::browser::ChromeWindowHider::start(path.to_string_lossy().to_lowercase())
        });
        let mut command = Command::new(&exe);
        command
            .arg("--url")
            .arg(&url)
            .arg("--download-directory")
            .arg(&staging)
            .arg("--descriptions")
            .arg("--embeds")
            .arg("--campaign-images")
            .arg("--json");
        if let Some(parent) = exe.parent() {
            command.current_dir(parent);
        }
        windows_no_console(&mut command);
        if let Some(shell) = crate::browser::headless_shell_path() {
            command.env("PUPPETEER_EXECUTABLE_PATH", shell);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                clear_staging(&staging);
                let _ = sender.send(RunEvent::Done(Err(format!(
                    "Could not start PatreonDownloader: {error}"
                ))));
                return;
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if let Some(stdout) = stdout {
            spawn_progress_reader(stdout, sender.clone());
        }
        let stderr_reader = stderr.map(|stderr| spawn_stderr_reader(stderr, sender.clone()));
        let status = child.wait();
        let stderr_text = stderr_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let result = match status {
            Ok(status) if status.success() => {
                let _ = sender.send(RunEvent::Progress(0.99, "Finalizing archive...".to_owned()));
                finalize_import(&staging, &archive, &url, &known_channels, &sender)
            }
            Ok(status) => {
                clear_staging(&staging);
                let message = tail(stderr_text.as_bytes(), 400);
                if message.is_empty() {
                    Err(format!("PatreonDownloader exited with status {status}."))
                } else {
                    Err(format!("PatreonDownloader failed: {message}"))
                }
            }
            Err(error) => {
                clear_staging(&staging);
                Err(format!("PatreonDownloader failed: {error}"))
            }
        };
        clear_staging(&staging);
        let _ = sender.send(RunEvent::Done(result));
    });
    receiver
}

fn progress_from_line(line: &str) -> Option<(f32, String)> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("crawling...") {
        return Some((0.01, "Crawling posts...".to_owned()));
    }
    if lower.contains("downloading...") {
        return Some((0.02, "Downloading media...".to_owned()));
    }
    let position = line.find("Downloaded ")?;
    let rest = &line[position + "Downloaded ".len()..];
    let (done, total) = rest.split_once('/')?;
    let done = done.trim().parse::<usize>().ok()?;
    let total = total
        .split_whitespace()
        .next()?
        .trim_end_matches(':')
        .parse::<usize>()
        .ok()?;
    if total == 0 {
        return None;
    }
    Some((
        (done as f32 / total as f32).clamp(0.0, 0.99),
        format!("Downloaded {done}/{total}"),
    ))
}

fn spawn_progress_reader<R: Read + Send + 'static>(stream: R, sender: Sender<RunEvent>) {
    thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if let Some((progress, message)) = progress_from_line(&line) {
                let _ = sender.send(RunEvent::Progress(progress, message));
            }
        }
    });
}

fn spawn_stderr_reader<R: Read + Send + 'static>(
    stream: R,
    sender: Sender<RunEvent>,
) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut tail = String::new();
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if let Some((progress, message)) = progress_from_line(&line) {
                let _ = sender.send(RunEvent::Progress(progress, message));
            }
            tail.push_str(&line);
            tail.push('\n');
            if tail.len() > 4000 {
                let cut = tail.len() - 4000;
                tail.drain(..cut);
            }
        }
        tail
    })
}

fn collect_streams(directory: &Path, since: SystemTime, output: &mut Vec<PathBuf>, depth: usize) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("quarantine"))
            {
                continue;
            }
            collect_streams(&path, since, output, depth - 1);
            continue;
        }
        let is_playlist = path
            .extension()
            .map(|extension| extension.eq_ignore_ascii_case("m3u8"))
            .unwrap_or(false);
        if !is_playlist {
            continue;
        }
        let fresh = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .map(|modified| modified >= since)
            .unwrap_or(true);
        if !fresh {
            continue;
        }
        let stable = path.with_extension("mp4");
        let stable_mkv = path.with_extension("mkv");
        if stable.is_file() || stable_mkv.is_file() {
            continue;
        }
        output.push(path);
    }
}

fn remove_stream_files(stream: &Path) {
    let _ = fs::remove_file(stream);
    for extension in ["ts", "m4s", "dwnldtmp"] {
        let sidecar = stream.with_extension(extension);
        if sidecar.is_file() {
            let _ = fs::remove_file(sidecar);
        }
    }
}

fn quarantine_stream(stream: &Path) -> Option<PathBuf> {
    let directory = stream.parent()?.join("quarantine");
    fs::create_dir_all(&directory).ok()?;
    let name = stream.file_name()?.to_string_lossy().into_owned();
    let mut target = directory.join(&name);
    if target.exists() {
        let stamp = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        target = directory.join(format!("{stamp}-{name}"));
    }
    fs::rename(stream, &target).ok()?;
    for extension in ["ts", "m4s", "dwnldtmp"] {
        let sidecar = stream.with_extension(extension);
        if sidecar.is_file() {
            if let Some(name) = sidecar.file_name() {
                let _ = fs::rename(&sidecar, directory.join(name));
            }
        }
    }
    Some(target)
}

#[cfg(windows)]
fn run_ffmpeg(command: &mut Command) -> Result<std::process::Output, String> {
    run_ffmpeg_limited(command, 10 * 60 * 1000, 1024 * 1024 * 1024)
}

#[cfg(windows)]
fn run_ffmpeg_limited(
    command: &mut Command,
    timeout_ms: u32,
    memory_limit: usize,
) -> Result<std::process::Output, String> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    const WAIT_TIMEOUT: u32 = 0x0000_0102;

    command.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let reader = child.stderr.take().map(|mut stderr| {
        thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = stderr.read_to_end(&mut buffer);
            buffer
        })
    });

    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if !job.is_null() {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            limits.ProcessMemoryLimit = memory_limit;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            let _ = AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE);
        }

        let wait = WaitForSingleObject(child.as_raw_handle() as HANDLE, timeout_ms);
        if wait == WAIT_TIMEOUT {
            if !job.is_null() {
                let _ = TerminateJobObject(job, 1);
            }
            let _ = child.kill();
        }
        let status = child.wait().map_err(|error| error.to_string())?;
        if !job.is_null() {
            let _ = CloseHandle(job);
        }
        let stderr = reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        Ok(std::process::Output {
            status,
            stdout: Vec::new(),
            stderr,
        })
    }
}

#[cfg(not(windows))]
fn run_ffmpeg(command: &mut Command) -> Result<std::process::Output, String> {
    command.output().map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn run_ffmpeg_limited(
    command: &mut Command,
    _timeout_ms: u32,
    _memory_limit: usize,
) -> Result<std::process::Output, String> {
    command.output().map_err(|error| error.to_string())
}

fn validate_media(output: &Path, ffmpeg: &Path) -> Result<f64, String> {
    let metadata = fs::metadata(output).map_err(|error| error.to_string())?;
    if metadata.len() == 0 {
        return Err("output file was empty".to_owned());
    }
    let ffprobe = ffmpeg.with_file_name("ffprobe.exe");
    if !ffprobe.is_file() {
        return Ok(0.0);
    }
    let result = Command::new(&ffprobe)
        .arg("-v")
        .arg("error")
        .arg("-show_entries")
        .arg("format=duration")
        .arg("-of")
        .arg("default=noprint_wrappers=1:nokey=1")
        .arg(output)
        .output()
        .map_err(|error| error.to_string())?;
    if !result.status.success() {
        return Err(format!("ffprobe failed: {}", tail(&result.stderr, 160)));
    }
    let text = String::from_utf8_lossy(&result.stdout);
    let duration = text
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("ffprobe returned no duration: {}", text.trim()))?;
    if duration <= 0.0 {
        return Err("ffprobe reported zero duration".to_owned());
    }
    Ok(duration)
}

fn post_id_from_stream(stream: &Path) -> Option<String> {
    let name = stream.file_name()?.to_string_lossy().to_lowercase();
    let stem = name.strip_suffix(".m3u8")?;
    let id = stem.strip_suffix("_post_video")?;
    (!id.is_empty()).then(|| id.to_owned())
}

fn channel_root(stream: &Path) -> Option<PathBuf> {
    let mut directory = stream.parent()?;
    for _ in 0..=4 {
        if fs::read_dir(directory)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                name.starts_with("page_") && name.ends_with(".json")
            })
        {
            return Some(directory.to_path_buf());
        }
        directory = directory.parent()?;
    }
    None
}

fn read_page_durations(channel: &Path) -> HashMap<String, f64> {
    let mut durations = HashMap::new();
    let Ok(entries) = fs::read_dir(channel) else {
        return durations;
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
        let Some(posts) = page.get("data").and_then(Value::as_array) else {
            continue;
        };
        for post in posts {
            let id = post.get("id").and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_u64().map(|number| number.to_string()))
            });
            let Some(id) = id else {
                continue;
            };
            let post_file = post
                .get("attributes")
                .and_then(|attrs| attrs.get("post_file"));
            let duration = post_file
                .and_then(|file| file.get("duration"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let url = post_file
                .and_then(|file| file.get("url"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if duration > 0.0 && url.ends_with(".m3u8") {
                durations.insert(id, duration);
            }
        }
    }
    durations
}

fn expected_duration_for(
    stream: &Path,
    cache: &mut HashMap<PathBuf, HashMap<String, f64>>,
) -> Option<f64> {
    let post_id = post_id_from_stream(stream)?;
    let root = channel_root(stream)?;
    let durations = cache
        .entry(root.clone())
        .or_insert_with(|| read_page_durations(&root));
    durations.get(&post_id).copied()
}

fn duration_mismatch(actual: f64, expected: f64) -> Option<String> {
    if actual <= 0.0 || expected <= 0.0 {
        return None;
    }
    let tolerance = (expected * 0.01).clamp(2.0, 30.0);
    if (actual - expected).abs() > tolerance {
        Some(format!(
            "duration {actual:.1}s does not match source {expected:.1}s (tolerance {tolerance:.1}s)"
        ))
    } else {
        None
    }
}

fn configure_conversion_command(
    command: &mut Command,
    format: ArchiveFormat,
    stream: &Path,
    output: &Path,
) {
    command
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-protocol_whitelist")
        .arg("file,http,https,tcp,tls,crypto,data")
        .arg("-i")
        .arg(stream);
    match format {
        ArchiveFormat::Mkv => {
            command.arg("-map").arg("0").arg("-c").arg("copy");
        }
        ArchiveFormat::H264 => {
            command
                .arg("-map")
                .arg("0:v:0?")
                .arg("-map")
                .arg("0:a:0?")
                .arg("-map")
                .arg("0:s:0?")
                .arg("-c")
                .arg("copy")
                .arg("-c:s")
                .arg("mov_text")
                .arg("-movflags")
                .arg("+faststart");
        }
        ArchiveFormat::H265 => {
            command
                .arg("-map")
                .arg("0:v:0?")
                .arg("-map")
                .arg("0:a:0?")
                .arg("-map")
                .arg("0:s:0?")
                .arg("-c:v")
                .arg("libx265")
                .arg("-crf")
                .arg("24")
                .arg("-preset")
                .arg("medium")
                .arg("-c:a")
                .arg("aac")
                .arg("-b:a")
                .arg("192k")
                .arg("-c:s")
                .arg("mov_text")
                .arg("-tag:v")
                .arg("hvc1")
                .arg("-movflags")
                .arg("+faststart");
        }
    }
    command.arg(output);
}

fn run_conversion(
    mut streams: Vec<PathBuf>,
    ffmpeg: PathBuf,
    delete_sources: bool,
    format: ArchiveFormat,
    sender: Sender<ConvertEvent>,
) {
    streams.sort();
    let total = streams.len();
    if total == 0 {
        let _ = sender.send(ConvertEvent::Done(Ok(0)));
        return;
    }

    let mut converted = 0_usize;
    let mut failures = Vec::new();
    let mut expected_cache: HashMap<PathBuf, HashMap<String, f64>> = HashMap::new();
    for (index, stream) in streams.iter().enumerate() {
        let name = stream
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let _ = sender.send(ConvertEvent::Progress(
            index as f32 / total as f32,
            format!("Converting {name}..."),
        ));
        let output = stream.with_extension(format.extension());
        let mut command = Command::new(&ffmpeg);
        configure_conversion_command(&mut command, format, stream, &output);
        windows_no_console(&mut command);
        let result = if format == ArchiveFormat::H265 {
            run_ffmpeg_limited(&mut command, 2 * 60 * 60 * 1000, 2 * 1024 * 1024 * 1024)
        } else {
            run_ffmpeg(&mut command)
        };
        match result {
            Ok(result) if result.status.success() => match validate_media(&output, &ffmpeg) {
                Ok(actual) => {
                    let mismatch = expected_duration_for(stream, &mut expected_cache)
                        .and_then(|expected| duration_mismatch(actual, expected));
                    if let Some(reason) = mismatch {
                        let _ = fs::remove_file(&output);
                        let quarantined = quarantine_stream(stream).is_some();
                        failures.push(format!(
                            "{name}: {reason}{}",
                            if quarantined {
                                " (source quarantined)"
                            } else {
                                ""
                            }
                        ));
                    } else {
                        converted += 1;
                        if delete_sources {
                            remove_stream_files(stream);
                        }
                    }
                }
                Err(reason) => {
                    let _ = fs::remove_file(&output);
                    let quarantined = quarantine_stream(stream).is_some();
                    failures.push(format!(
                        "{name}: {reason}{}",
                        if quarantined {
                            " (source quarantined)"
                        } else {
                            ""
                        }
                    ));
                }
            },
            Ok(result) => {
                let _ = fs::remove_file(&output);
                let quarantined = quarantine_stream(stream).is_some();
                failures.push(format!(
                    "{name}: {}{}",
                    tail(&result.stderr, 160),
                    if quarantined {
                        " (source quarantined)"
                    } else {
                        ""
                    }
                ));
            }
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }

    let _ = sender.send(ConvertEvent::Progress(1.0, "Finishing...".to_owned()));
    if failures.is_empty() {
        let _ = sender.send(ConvertEvent::Done(Ok(converted)));
    } else {
        let detail = failures
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        let more = if failures.len() > 3 {
            format!(" (+{} more)", failures.len() - 3)
        } else {
            String::new()
        };
        let message = if converted == 0 {
            format!(
                "No streams could be converted. The temporary links may have expired. {detail}{more}"
            )
        } else {
            format!(
                "Archived {converted} stream(s), but {} failed: {detail}{more}",
                failures.len()
            )
        };
        let _ = sender.send(ConvertEvent::Done(Err(message)));
    }
}

pub fn start_conversion(
    archive: PathBuf,
    since: SystemTime,
    ffmpeg: PathBuf,
    delete_sources: bool,
    format: ArchiveFormat,
) -> Receiver<ConvertEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut streams = Vec::new();
        collect_streams(&archive, since, &mut streams, 4);
        run_conversion(streams, ffmpeg, delete_sources, format, sender);
    });
    receiver
}

pub fn start_channel_conversion(
    channel: PathBuf,
    ffmpeg: PathBuf,
    format: ArchiveFormat,
) -> Receiver<ConvertEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut streams = Vec::new();
        collect_streams(&channel, SystemTime::UNIX_EPOCH, &mut streams, 2);
        run_conversion(streams, ffmpeg, true, format, sender);
    });
    receiver
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MigrationPlan {
    Skip,
    Remux,
    Encode,
}

fn probe_video(path: &Path, ffmpeg: &Path) -> Result<(String, f64), String> {
    let ffprobe = ffmpeg.with_file_name("ffprobe.exe");
    if !ffprobe.is_file() {
        return Err("ffprobe was not found; cannot inspect this video.".to_owned());
    }
    let output = Command::new(&ffprobe)
        .arg("-v")
        .arg("error")
        .arg("-select_streams")
        .arg("v:0")
        .arg("-show_entries")
        .arg("stream=codec_name:format=duration")
        .arg("-of")
        .arg("json")
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("ffprobe failed: {}", tail(&output.stderr, 160)));
    }
    let value =
        serde_json::from_slice::<Value>(&output.stdout).map_err(|error| error.to_string())?;
    let codec = value
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|streams| streams.first())
        .and_then(|stream| stream.get("codec_name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let duration = value
        .get("format")
        .and_then(|format| format.get("duration"))
        .and_then(|duration| {
            duration
                .as_f64()
                .or_else(|| duration.as_str().and_then(|text| text.parse::<f64>().ok()))
        })
        .unwrap_or(0.0);
    if codec.is_empty() {
        return Err("ffprobe did not find a video stream.".to_owned());
    }
    Ok((codec, duration))
}

fn migration_plan(format: ArchiveFormat, codec: &str, extension: &str) -> MigrationPlan {
    let target_extension = format.extension();
    let same_container = extension.eq_ignore_ascii_case(target_extension);
    let same_codec = match format {
        ArchiveFormat::Mkv => true,
        ArchiveFormat::H264 => codec.eq_ignore_ascii_case("h264"),
        ArchiveFormat::H265 => codec.eq_ignore_ascii_case("hevc"),
    };
    if same_container && same_codec {
        MigrationPlan::Skip
    } else if same_codec || format == ArchiveFormat::Mkv {
        MigrationPlan::Remux
    } else {
        MigrationPlan::Encode
    }
}

fn configure_migration_command(
    command: &mut Command,
    format: ArchiveFormat,
    plan: MigrationPlan,
    source: &Path,
    output: &Path,
) {
    command
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(source);
    match (format, plan) {
        (ArchiveFormat::Mkv, _) => {
            command.arg("-map").arg("0").arg("-c").arg("copy");
        }
        (ArchiveFormat::H264, MigrationPlan::Remux) => {
            command
                .arg("-map")
                .arg("0:v:0?")
                .arg("-map")
                .arg("0:a:0?")
                .arg("-map")
                .arg("0:s:0?")
                .arg("-c")
                .arg("copy")
                .arg("-c:s")
                .arg("mov_text")
                .arg("-movflags")
                .arg("+faststart");
        }
        (ArchiveFormat::H264, _) => {
            command
                .arg("-map")
                .arg("0:v:0?")
                .arg("-map")
                .arg("0:a:0?")
                .arg("-map")
                .arg("0:s:0?")
                .arg("-c:v")
                .arg("libx264")
                .arg("-crf")
                .arg("20")
                .arg("-preset")
                .arg("medium")
                .arg("-c:a")
                .arg("aac")
                .arg("-b:a")
                .arg("192k")
                .arg("-c:s")
                .arg("mov_text")
                .arg("-movflags")
                .arg("+faststart");
        }
        (ArchiveFormat::H265, MigrationPlan::Remux) => {
            command
                .arg("-map")
                .arg("0:v:0?")
                .arg("-map")
                .arg("0:a:0?")
                .arg("-map")
                .arg("0:s:0?")
                .arg("-c")
                .arg("copy")
                .arg("-c:s")
                .arg("mov_text")
                .arg("-tag:v")
                .arg("hvc1")
                .arg("-movflags")
                .arg("+faststart");
        }
        (ArchiveFormat::H265, _) => {
            command
                .arg("-map")
                .arg("0:v:0?")
                .arg("-map")
                .arg("0:a:0?")
                .arg("-map")
                .arg("0:s:0?")
                .arg("-c:v")
                .arg("libx265")
                .arg("-crf")
                .arg("24")
                .arg("-preset")
                .arg("medium")
                .arg("-c:a")
                .arg("aac")
                .arg("-b:a")
                .arg("192k")
                .arg("-c:s")
                .arg("mov_text")
                .arg("-tag:v")
                .arg("hvc1")
                .arg("-movflags")
                .arg("+faststart");
        }
    }
    command.arg(output);
}

fn migrate_video(source: &Path, ffmpeg: &Path, format: ArchiveFormat) -> Result<bool, String> {
    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    let (codec, source_duration) = probe_video(source, ffmpeg)?;
    let plan = migration_plan(format, &codec, extension);
    if plan == MigrationPlan::Skip {
        return Ok(false);
    }
    let target = source.with_extension(format.extension());
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_owned());
    let temporary = source.with_file_name(format!("{stem}.seshat-migrate.{}", format.extension()));
    let _ = fs::remove_file(&temporary);
    let mut command = Command::new(ffmpeg);
    configure_migration_command(&mut command, format, plan, source, &temporary);
    windows_no_console(&mut command);
    let (timeout, memory) = if plan == MigrationPlan::Encode {
        (2 * 60 * 60 * 1000, 2 * 1024 * 1024 * 1024)
    } else {
        (10 * 60 * 1000, 1024 * 1024 * 1024)
    };
    let result = run_ffmpeg_limited(&mut command, timeout, memory);
    let result = match result {
        Ok(output) if output.status.success() => validate_media(&temporary, ffmpeg),
        Ok(output) => Err(format!("ffmpeg failed: {}", tail(&output.stderr, 240))),
        Err(error) => Err(error),
    };
    let duration = match result {
        Ok(duration) => duration,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    if let Some(reason) = duration_mismatch(duration, source_duration) {
        let _ = fs::remove_file(&temporary);
        return Err(reason);
    }
    if target.exists() {
        fs::remove_file(&target)
            .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
    }
    fs::rename(&temporary, &target)
        .map_err(|error| format!("Could not move the converted video: {error}"))?;
    if source != target && source.exists() {
        let _ = fs::remove_file(source);
    }
    Ok(true)
}

pub fn start_archive_migration(
    files: Vec<PathBuf>,
    ffmpeg: PathBuf,
    format: ArchiveFormat,
) -> Receiver<ConvertEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let total = files.len();
        if total == 0 {
            let _ = sender.send(ConvertEvent::Done(Ok(0)));
            return;
        }
        let mut converted = 0usize;
        let mut skipped = 0usize;
        let mut failures = Vec::new();
        for (index, file) in files.iter().enumerate() {
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let _ = sender.send(ConvertEvent::Progress(
                index as f32 / total as f32,
                format!("Converting {name}..."),
            ));
            match migrate_video(file, &ffmpeg, format) {
                Ok(true) => converted += 1,
                Ok(false) => skipped += 1,
                Err(error) => failures.push(format!("{name}: {error}")),
            }
        }
        let _ = sender.send(ConvertEvent::Progress(
            1.0,
            format!("Converted {converted}; skipped {skipped}."),
        ));
        if failures.is_empty() {
            let _ = sender.send(ConvertEvent::Done(Ok(converted)));
        } else {
            let details = failures
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ");
            let more = if failures.len() > 3 {
                format!(" (+{} more)", failures.len() - 3)
            } else {
                String::new()
            };
            let _ = sender.send(ConvertEvent::Done(Err(format!(
                "Converted {converted}, skipped {skipped}, {} failed: {details}{more}",
                failures.len()
            ))));
        }
    });
    receiver
}

const PLACEHOLDER_HEADER: &str = "#EXTM3U\n# Seshat Archive archived stream placeholder\n";

fn is_placeholder(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|text| text.starts_with("#EXTM3U\n# Seshat Archive archived stream placeholder"))
        .unwrap_or(false)
}

pub fn cleanup_placeholders(archive: &Path) {
    let Ok(channels) = fs::read_dir(archive) else {
        return;
    };
    for channel in channels.flatten() {
        let channel_path = channel.path();
        if !channel_path.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&channel_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_playlist = path
                .extension()
                .map(|extension| extension.eq_ignore_ascii_case("m3u8"))
                .unwrap_or(false);
            if is_playlist && is_placeholder(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn create_placeholders(channel: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(channel) else {
        return Vec::new();
    };
    let mut created = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_archived = path
            .extension()
            .map(|extension| {
                extension.eq_ignore_ascii_case("mp4") || extension.eq_ignore_ascii_case("mkv")
            })
            .unwrap_or(false);
        if !is_archived {
            continue;
        }
        let placeholder = path.with_extension("m3u8");
        if placeholder.exists() {
            if is_placeholder(&placeholder) {
                created.push(placeholder);
            }
            continue;
        }
        if fs::write(&placeholder, PLACEHOLDER_HEADER).is_ok() {
            created.push(placeholder);
        }
    }
    created
}

fn remove_placeholders(placeholders: Vec<PathBuf>) {
    for path in placeholders {
        if is_placeholder(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

fn run_channel_downloader(
    exe: &Path,
    url: &str,
    channel: &Path,
    sender: &Sender<UpdateEvent>,
) -> Result<(), String> {
    let _ = sender.send(UpdateEvent::Status("Contacting Patreon...".to_owned()));
    let mut command = Command::new(exe);
    command
        .arg("--url")
        .arg(url)
        .arg("--download-directory")
        .arg(channel)
        .arg("--descriptions")
        .arg("--embeds")
        .arg("--campaign-images")
        .arg("--json")
        .arg("--file-exists-action")
        .arg("KeepExisting");
    if let Some(parent) = exe.parent() {
        command.current_dir(parent);
    }
    windows_no_console(&mut command);
    if let Some(shell) = crate::browser::headless_shell_path() {
        command.env("PUPPETEER_EXECUTABLE_PATH", shell);
    }
    match command.output() {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let message = tail(&output.stderr, 400);
            if message.is_empty() {
                Err(format!(
                    "PatreonDownloader exited with status {}.",
                    output.status
                ))
            } else {
                Err(format!("PatreonDownloader failed: {message}"))
            }
        }
        Err(error) => Err(format!("Could not start PatreonDownloader: {error}")),
    }
}

pub fn start_channel_update(
    exe: PathBuf,
    url: String,
    channel: PathBuf,
    ffmpeg: Option<PathBuf>,
    convert: bool,
    format: ArchiveFormat,
) -> Receiver<UpdateEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = fs::create_dir_all(&channel);
        let _ = sender.send(UpdateEvent::Status("Contacting Patreon...".to_owned()));
        let profile = crate::browser::prepare_downloader_profile(&exe);
        let _hider = profile.as_ref().map(|path| {
            crate::browser::ChromeWindowHider::start(path.to_string_lossy().to_lowercase())
        });
        let placeholders = create_placeholders(&channel);
        let result = run_channel_downloader(&exe, &url, &channel, &sender);
        remove_placeholders(placeholders);

        match result {
            Ok(()) => {
                if !convert {
                    let _ = sender.send(UpdateEvent::Done(Ok(0)));
                    return;
                }
                let Some(ffmpeg) = ffmpeg else {
                    let _ = sender.send(UpdateEvent::Done(Err(
                        "Update downloaded, but FFmpeg is not installed for archival.".to_owned(),
                    )));
                    return;
                };
                let conversion = start_channel_conversion(channel.clone(), ffmpeg, format);
                loop {
                    match conversion.recv() {
                        Ok(ConvertEvent::Progress(_, message)) => {
                            let _ = sender.send(UpdateEvent::Status(message));
                        }
                        Ok(ConvertEvent::Done(Ok(count))) => {
                            let _ = sender.send(UpdateEvent::Done(Ok(count)));
                            break;
                        }
                        Ok(ConvertEvent::Done(Err(error))) => {
                            let _ = sender.send(UpdateEvent::Done(Err(error)));
                            break;
                        }
                        Err(_) => {
                            let _ = sender.send(UpdateEvent::Done(Err(
                                "The archival conversion stopped unexpectedly.".to_owned(),
                            )));
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                let _ = sender.send(UpdateEvent::Done(Err(error)));
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_patreon_downloader_progress_lines() {
        let (progress, message) =
            progress_from_line("2026-01-01 INFO Downloaded 3/10: https://example.test/file")
                .expect("progress line");
        assert!((progress - 0.3).abs() < 1e-6);
        assert_eq!(message, "Downloaded 3/10");
        assert_eq!(
            progress_from_line("2026-01-01 INFO Downloading..."),
            Some((0.02, "Downloading media...".to_owned()))
        );
        assert_eq!(
            progress_from_line("2026-01-01 INFO Crawling..."),
            Some((0.01, "Crawling posts...".to_owned()))
        );
        assert_eq!(progress_from_line("nothing useful"), None);
    }

    #[test]
    fn migration_plans_pick_skip_remux_or_encode() {
        assert_eq!(
            migration_plan(ArchiveFormat::H264, "h264", "mp4"),
            MigrationPlan::Skip
        );
        assert_eq!(
            migration_plan(ArchiveFormat::H264, "h264", "mkv"),
            MigrationPlan::Remux
        );
        assert_eq!(
            migration_plan(ArchiveFormat::H264, "hevc", "mp4"),
            MigrationPlan::Encode
        );
        assert_eq!(
            migration_plan(ArchiveFormat::Mkv, "h264", "mp4"),
            MigrationPlan::Remux
        );
        assert_eq!(
            migration_plan(ArchiveFormat::Mkv, "hevc", "mkv"),
            MigrationPlan::Skip
        );
        assert_eq!(
            migration_plan(ArchiveFormat::H265, "hevc", "mkv"),
            MigrationPlan::Remux
        );
        assert_eq!(
            migration_plan(ArchiveFormat::H265, "h264", "mp4"),
            MigrationPlan::Encode
        );
    }

    #[test]
    #[ignore]
    fn migration_smoke_remuxes_and_reencodes() {
        let dir =
            std::env::temp_dir().join(format!("seshat-migration-smoke-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ffmpeg = std::env::var_os("PATH")
            .into_iter()
            .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
            .map(|directory| directory.join("ffmpeg.exe"))
            .find(|path| path.is_file())
            .expect("ffmpeg is required for this ignored smoke test");
        let source = dir.join("source.mp4");
        let status = Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x90:rate=12:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&source)
            .status()
            .expect("ffmpeg is required for this ignored smoke test");
        assert!(status.success());

        assert_eq!(
            migrate_video(&source, &ffmpeg, ArchiveFormat::Mkv),
            Ok(true)
        );
        let mkv = source.with_extension("mkv");
        assert!(mkv.is_file());
        assert!(!source.exists());

        assert_eq!(migrate_video(&mkv, &ffmpeg, ArchiveFormat::H264), Ok(true));
        assert!(source.is_file());
        assert!(!mkv.exists());
        assert_eq!(
            migrate_video(&source, &ffmpeg, ArchiveFormat::H264),
            Ok(false)
        );
        assert_eq!(
            migrate_video(&source, &ffmpeg, ArchiveFormat::H265),
            Ok(true)
        );
        let (codec, _) = probe_video(&source, &ffmpeg).unwrap();
        assert_eq!(codec, "hevc");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn placeholders_protect_converted_streams_and_real_playlists() {
        let dir =
            std::env::temp_dir().join(format!("seshat-placeholder-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(dir.join("archived.mp4"), b"mp4").unwrap();
        fs::write(dir.join("existing.m3u8"), b"#EXTM3U\nreal").unwrap();
        let first = create_placeholders(&dir);
        assert!(dir.join("archived.m3u8").is_file());
        assert!(!dir.join("existing.mp4").is_file());
        assert_eq!(first.len(), 1);

        fs::write(
            dir.join("archived.m3u8"),
            b"#EXTM3U\n# real remote playlist",
        )
        .unwrap();
        remove_placeholders(first);
        assert!(dir.join("archived.m3u8").is_file());

        fs::write(dir.join("second.mp4"), b"mp4").unwrap();
        let second = create_placeholders(&dir);
        assert!(dir.join("second.m3u8").is_file());
        remove_placeholders(second);
        assert!(!dir.join("second.m3u8").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
