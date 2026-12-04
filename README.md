<p align="center">
  <img src="assets/readme/hero.svg" alt="Seshat Archive" width="100%">
</p>

<p align="center">
  <a href="https://github.com/idevslop/seshat-archive/releases/latest">
    <img src="https://img.shields.io/badge/DOWNLOAD-LATEST%20RELEASE-111111?style=for-the-badge&logo=github&logoColor=white" alt="Download the latest release">
  </a>
</p>

<p align="center">
  <b>A native Windows app for downloading, archiving, and playing Patreon posts.</b>
</p>

<p align="center">
  <img src="assets/readme/screens/grid-5.png" alt="Seshat Archive: welcome, gallery, appearance, and player screens" width="78%">
</p>

## Preview



https://github.com/user-attachments/assets/4124018e-727f-44ed-808c-86ff3d34bab1



## What it does

Seshat Archive turns exported Patreon folders into a local, searchable library, and can download new creators or posts into it. The interface is native Rust and egui; downloads use PatreonDownloader with a local, signed-in Chrome profile, without opening a visible browser window.

### Library

- Every channel folder becomes a channel page with banners, avatars, counts, and a tagline.
- Search titles and descriptions, switch between All, Videos, Images, and Text posts, use auto-discovered category chips, and sort by newest, oldest, or longest.
- Image posts keep their original aspect ratios in a collage-style grid, and the single-photo reader never stretches artwork.
- Bookmark videos, keep a watch history, continue unfinished videos, and see progress bars directly on thumbnails.
- Layouts resize fluidly and stay readable at different window sizes without automatic zoom jumps.

### Downloads and archival

- Paste a creator page or a single post URL to archive it.
- Sign in to Patreon once. The session is stored locally and shown as a signed-in badge; it can be signed out or forgotten from Settings.
- PatreonDownloader runs in the background through a local Chrome profile. No Chrome window appears during normal downloads.
- Temporary Patreon HLS streams can be converted into permanent MP4 files, with available subtitles embedded by FFmpeg.
- Per-channel options include auto-update, archive-as-MP4, manual update, and channel deletion.
- Install PatreonDownloader and FFmpeg from Settings, with progress and status reporting.
- Multiple app windows can be open at once.

### Playback

- Embedded libmpv playback with movie-style overlay controls and rounded video corners.
- Resume where you stopped, seek, change volume, mute, toggle subtitles, and fine-tune caption timing.
- Theater mode and fullscreen playback, plus an Up next list for the current channel.
- External playback through mpv, ffplay, or VLC when embedded playback is unavailable or preferred.
- Watch progress is preserved across restarts and app updates.

### Customize and maintain

- Dark and light monochrome themes with ten accent colors.
- Search, filters, categories, sorting, and a guided first-run tour; replay the tour from Settings > About.
- Loading screen and asynchronous catalog loading keep startup responsive.
- Rescan archive folders, inspect and clear cached artwork, and open the archive folder from Settings.
- Check for updates, download a new release, and restart into it from Settings > About.
- Support the project through the crypto link in Settings > About.

## Storage and privacy

- The default archive root is `C:\Patreon`. Set `PATREON_DIR` to use another folder.
- General settings live in `%APPDATA%\SeshatArchive\settings.json`.
- Bookmarks, history, and playback progress live in `%APPDATA%\SeshatArchive\library-state.json`, so they survive updates.
- The Chrome sign-in profile lives in `%APPDATA%\SeshatArchive\browser-profile`.
- PatreonDownloader and FFmpeg are installed under `%APPDATA%\SeshatArchive\tools`.
- Generated thumbnails, posters, display images, and mirrored remote artwork are cached locally.
- No telemetry or analytics are collected. Network access is limited to Patreon downloads, GitHub update checks, and the links you open yourself.

## Third-party tools

Seshat installs and drives these projects:

- [PatreonDownloader](https://github.com/AlexCSDev/PatreonDownloader) — fetches posts, metadata, and media from Patreon.
- [FFmpeg](https://github.com/FFmpeg-Builds/FFmpeg-Builds) — converts HLS streams to MP4 and embeds subtitles.

In-app playback uses [libmpv](https://github.com/mpv-player/mpv); without it, Seshat falls back to mpv, ffplay, or VLC.

## Build

Requirements: **Windows 10/11** and **Rust 1.95+**.

```bat
run.bat
```

or:

```bat
cargo run --release
```

Build a standalone executable:

```bat
build.bat
```

The binary is written to `target\release\SeshatArchive.exe`. Prebuilt binaries are on the [latest release](https://github.com/idevslop/seshat-archive/releases/latest).

## Notes

- New downloads need a Patreon sign-in. The session is stored locally under `%APPDATA%\SeshatArchive`.
- **Settings > Library > Open folder** reveals the archive in Explorer.
- In-app playback is optional; add `libmpv-2.dll` under `%APPDATA%\SeshatArchive\tools\libmpv`.
- Patreon's signed stream URLs expire. Convert HLS streams soon after downloading; the catalog and cached artwork keep working.
- The hidden Chrome profile is only used by PatreonDownloader. It is separate from your normal browser profile.

## Support

If Seshat has been useful, crypto tips are welcome: [zaps.bio/support/xSx1dS](https://zaps.bio/support/xSx1dS). Or directly via lightning: idevslop@strike.me

## License

Seshat Archive is released under the [MIT License](LICENSE).
