use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use serde_json::Value;

const DEFAULT_API: &str = "https://api.github.com/repos/idevslop/seshat-archive/releases/latest";
const USER_AGENT: &str = "SeshatArchive/0.1 (+https://github.com/idevslop/seshat-archive)";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
    pub html_url: String,
}

pub enum DownloadEvent {
    Progress(f32, String),
    Done(Result<PathBuf, String>),
}

pub fn start_check() -> Receiver<Result<Option<ReleaseInfo>, String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(check_latest());
    });
    receiver
}

fn check_latest() -> Result<Option<ReleaseInfo>, String> {
    let response = match ureq::get(DEFAULT_API)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(error) => return Err(format!("Could not check for updates: {error}")),
    };
    let body = response
        .into_string()
        .map_err(|error| format!("Could not read the update information: {error}"))?;
    let value = serde_json::from_str::<Value>(&body)
        .map_err(|error| format!("Could not parse the update information: {error}"))?;

    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let version = tag.trim_start_matches('v').to_owned();
    if version.is_empty() || !is_newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }

    let html_url = value
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/idevslop/seshat-archive/releases")
        .to_owned();
    let assets = value
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "The latest release has no downloadable files.".to_owned())?;

    let mut best: Option<(i32, String, String)> = None;
    for asset in assets {
        let name = asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let score = if lower.ends_with(".exe") {
            if lower.contains("seshat") { 100 } else { 80 }
        } else if lower.ends_with(".zip") {
            if lower.contains("seshat") {
                70
            } else if lower.contains("win") {
                60
            } else {
                40
            }
        } else {
            -1
        };
        if score > best.as_ref().map(|(score, _, _)| *score).unwrap_or(-1) {
            best = Some((score, name.to_owned(), url.to_owned()));
        }
    }

    let Some((_, asset_name, download_url)) = best else {
        return Err("The latest release has no Windows download.".to_owned());
    };

    Ok(Some(ReleaseInfo {
        version,
        asset_name,
        download_url,
        html_url,
    }))
}

fn is_newer(latest: &str, current: &str) -> bool {
    let Some(latest) = version_parts(latest) else {
        return false;
    };
    let Some(current) = version_parts(current) else {
        return false;
    };
    latest > current
}

fn version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let version = version.trim().trim_start_matches('v');
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().unwrap_or(0);
    let patch = parts.next().unwrap_or("0").parse().unwrap_or(0);
    Some((major, minor, patch))
}

pub fn start_download(release: ReleaseInfo) -> Receiver<DownloadEvent> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let progress_sender = sender.clone();
        let result = download_release(&release, &move |progress, message| {
            let _ = progress_sender.send(DownloadEvent::Progress(progress, message));
        });
        let _ = sender.send(DownloadEvent::Done(result));
    });
    receiver
}

fn update_root() -> PathBuf {
    std::env::temp_dir().join("SeshatArchive-update")
}

fn download_release(
    release: &ReleaseInfo,
    progress: &impl Fn(f32, String),
) -> Result<PathBuf, String> {
    let root = update_root();
    let downloads = root.join("download");
    let extracted = root.join("extracted");
    let _ = fs::remove_dir_all(&downloads);
    let _ = fs::remove_dir_all(&extracted);
    fs::create_dir_all(&downloads)
        .map_err(|error| format!("Could not create the update folder: {error}"))?;

    let file_name = Path::new(&release.asset_name)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "SeshatArchive.exe".to_owned());
    let destination = downloads.join(&file_name);
    progress(0.0, "Downloading update...".to_owned());
    download_file(&release.download_url, &destination, progress)?;

    let lower = file_name.to_ascii_lowercase();
    let executable = if lower.ends_with(".exe") {
        destination
    } else if lower.ends_with(".zip") {
        fs::create_dir_all(&extracted)
            .map_err(|error| format!("Could not create the update folder: {error}"))?;
        progress(0.98, "Extracting update...".to_owned());
        let mut command = Command::new("tar.exe");
        command
            .arg("-xf")
            .arg(&destination)
            .arg("-C")
            .arg(&extracted)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        windows_no_console(&mut command);
        let status = command
            .status()
            .map_err(|error| format!("Could not extract the update: {error}"))?;
        if !status.success() {
            return Err("The update archive could not be extracted.".to_owned());
        }
        find_executable(&extracted, 5)
            .ok_or_else(|| "The update archive did not contain SeshatArchive.exe.".to_owned())?
    } else {
        return Err("The latest release does not contain a Windows executable.".to_owned());
    };

    if !is_executable_file(&executable) {
        return Err("The downloaded update is not a valid Windows executable.".to_owned());
    }
    progress(1.0, "Update downloaded.".to_owned());
    Ok(executable)
}

fn download_file(
    url: &str,
    destination: &Path,
    progress: &impl Fn(f32, String),
) -> Result<(), String> {
    let response = ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .timeout(std::time::Duration::from_secs(300))
        .call()
        .map_err(|error| format!("Could not download the update: {error}"))?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok());
    let mut reader = response.into_reader();
    let mut file = File::create(destination)
        .map_err(|error| format!("Could not create the update file: {error}"))?;
    let mut buffer = [0u8; 128 * 1024];
    let mut downloaded = 0u64;
    let mut reported = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("Update download interrupted: {error}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| format!("Could not write the update file: {error}"))?;
        downloaded += read as u64;
        if downloaded - reported >= 512 * 1024 || read < buffer.len() {
            reported = downloaded;
            let fraction = total
                .map(|total| (downloaded as f32 / total.max(1) as f32).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            progress(
                fraction,
                format!(
                    "Downloading update... {:.1} MB",
                    downloaded as f64 / (1024.0 * 1024.0)
                ),
            );
        }
    }
    if downloaded == 0 {
        return Err("The update download was empty.".to_owned());
    }
    Ok(())
}

fn find_executable(directory: &Path, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(directory).ok()?;
    let mut fallback = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_executable(&path, depth - 1) {
                return Some(found);
            }
            continue;
        }
        let name = path.file_name()?.to_string_lossy();
        if name.eq_ignore_ascii_case("SeshatArchive.exe") {
            return Some(path);
        }
        if name.to_ascii_lowercase().ends_with(".exe") {
            fallback = Some(path);
        }
    }
    fallback
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic).is_ok() && &magic == b"MZ"
}

pub fn install_and_restart(new_executable: &Path) -> Result<(), String> {
    if !new_executable.is_file() || !is_executable_file(new_executable) {
        return Err("The downloaded update is not a valid executable.".to_owned());
    }
    let current = std::env::current_exe()
        .map_err(|error| format!("Could not locate the current executable: {error}"))?;
    let parent = current
        .parent()
        .ok_or_else(|| "Could not locate the application folder.".to_owned())?;

    let probe = parent.join(".seshat-update-write-test");
    if let Err(error) = fs::write(&probe, b"test") {
        return Err(format!(
            "Seshat cannot replace its own executable in this folder: {error}. Move Seshat to a writable folder and try again."
        ));
    }
    let _ = fs::remove_file(&probe);

    let install_dir = update_root().join("install");
    let _ = fs::remove_dir_all(&install_dir);
    fs::create_dir_all(&install_dir)
        .map_err(|error| format!("Could not create the update installer: {error}"))?;
    let script = install_dir.join("install-update.cmd");
    let body = format!(
        "@echo off\r\nsetlocal\r\nset \"NEW={}\"\r\nset \"OLD={}\"\r\nfor /L %%i in (1,1,60) do (\r\n  copy /Y \"%NEW%\" \"%OLD%\" >nul 2>&1\r\n  if not errorlevel 1 goto launch\r\n  timeout /t 1 /nobreak >nul\r\n)\r\nexit /b 1\r\n:launch\r\nstart \"\" \"%OLD%\"\r\ndel \"%~f0\" >nul 2>&1\r\nexit /b 0\r\n",
        new_executable.display(),
        current.display()
    );
    fs::write(&script, body)
        .map_err(|error| format!("Could not create the update installer: {error}"))?;

    let mut command = Command::new("cmd.exe");
    command
        .arg("/C")
        .arg("call")
        .arg(&script)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    windows_no_console(&mut command);
    command
        .spawn()
        .map_err(|error| format!("Could not start the update installer: {error}"))?;
    Ok(())
}

fn windows_no_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}
