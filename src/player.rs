use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::Post;

#[derive(Clone, Debug)]
pub enum PlayerKind {
    Mpv(PathBuf),
    Ffplay(PathBuf),
    Vlc(PathBuf),
}

impl PlayerKind {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Mpv(_) => "mpv",
            Self::Ffplay(_) => "ffplay",
            Self::Vlc(_) => "VLC",
        }
    }
}

fn is_executable(path: &Path) -> bool {
    path.is_file()
}

fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for name in names {
            let candidate = directory.join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn env_path(name: &str) -> Option<PathBuf> {
    let value = std::env::var_os(name)?;
    let path = PathBuf::from(value);
    is_executable(&path).then_some(path)
}

fn find_mpv() -> Option<PlayerKind> {
    if let Some(path) = env_path("MPV_PATH") {
        return Some(PlayerKind::Mpv(path));
    }
    if let Some(path) = find_in_path(&["mpv.exe"]) {
        return Some(PlayerKind::Mpv(path));
    }

    // Chocolatey installs mpv.exe beside the mpv.com shim.
    if let Some(program_data) = std::env::var_os("ProgramData") {
        let candidate = PathBuf::from(program_data)
            .join("chocolatey")
            .join("lib")
            .join("mpvio.install")
            .join("tools")
            .join("mpv.exe");
        if is_executable(&candidate) {
            return Some(PlayerKind::Mpv(candidate));
        }
    }
    None
}

fn find_ffplay() -> Option<PlayerKind> {
    if let Some(path) = env_path("FFPLAY_PATH") {
        return Some(PlayerKind::Ffplay(path));
    }
    find_in_path(&["ffplay.exe"]).map(PlayerKind::Ffplay)
}

fn find_vlc() -> Option<PlayerKind> {
    if let Some(path) = env_path("VLC_PATH") {
        return Some(PlayerKind::Vlc(path));
    }
    if let Some(path) = find_in_path(&["vlc.exe"]) {
        return Some(PlayerKind::Vlc(path));
    }
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let candidate = PathBuf::from(program_files)
            .join("VideoLAN")
            .join("VLC")
            .join("vlc.exe");
        if is_executable(&candidate) {
            return Some(PlayerKind::Vlc(candidate));
        }
    }
    None
}

pub fn find_player() -> Option<PlayerKind> {
    find_mpv().or_else(find_ffplay).or_else(find_vlc)
}

pub fn find_player_for(preference: &str) -> Option<PlayerKind> {
    let preferred = match preference {
        "embedded" => find_mpv(),
        "mpv" => find_mpv(),
        "ffplay" => find_ffplay(),
        "vlc" => find_vlc(),
        _ => find_mpv().or_else(find_player),
    };
    preferred.or_else(find_player)
}

fn windows_no_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

pub fn play(post: &Post, player: &PlayerKind, watch_dir: &Path) -> Result<(), String> {
    let video = post
        .video_path
        .as_ref()
        .ok_or_else(|| "This post has no local video playlist.".to_owned())?;
    if !video.is_file() {
        return Err(format!("Playlist not found: {}", video.display()));
    }
    let _ = std::fs::create_dir_all(watch_dir);
    let title = format!("Seshat Archive — {}", post.title);

    let mut command = match player {
        PlayerKind::Mpv(path) => {
            let mut command = Command::new(path);
            command
                .arg("--no-config")
                .arg("--force-window=yes")
                .arg("--keep-open=no")
                .arg("--save-position-on-quit=yes")
                .arg(format!(
                    "--watch-later-directory={}",
                    watch_dir.to_string_lossy()
                ))
                .arg(format!("--title={title}"))
                .arg("--autofit=1280x720")
                .arg(
                    "--demuxer-lavf-o-append=protocol_whitelist=file,http,https,tcp,tls,crypto,data",
                )
                .arg("--http-header-fields-append=Referer: https://www.patreon.com/")
                .arg(video);
            command
        }
        PlayerKind::Ffplay(path) => {
            let mut command = Command::new(path);
            command
                .arg("-hide_banner")
                .arg("-loglevel")
                .arg("warning")
                .arg("-autoexit")
                .arg("-window_title")
                .arg(&title)
                .arg("-protocol_whitelist")
                .arg("file,http,https,tcp,tls,crypto,data")
                .arg(video);
            command
        }
        PlayerKind::Vlc(path) => {
            let mut command = Command::new(path);
            command
                .arg("--play-and-exit")
                .arg(format!("--meta-title={title}"))
                .arg("--http-referrer=https://www.patreon.com/")
                .arg(video);
            command
        }
    };

    windows_no_console(&mut command);
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start {}: {error}", player.name()))
}
