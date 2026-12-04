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

<p align="center">
  <a href="https://idevslop.github.io/seshat-archive/assets/readme/preview.mp4">
    <img src="assets/readme/preview-poster.jpg" alt="Watch the 35-second Seshat Archive preview" width="78%">
  </a>
</p>

<p align="center"><a href="https://idevslop.github.io/seshat-archive/assets/readme/preview.mp4">Watch the 35-second preview</a></p>

## What it does

Seshat Archive turns exported Patreon folders into a local, searchable library — and can download new creators or posts into it. Everything runs natively: no browser, no server, no database.

- **Browse** - every channel folder becomes a channel page with banners, cards, an image gallery, search, post filters, auto-discovered categories, and sorting.
- **Download** — paste a creator or post URL, sign in to Patreon once, and Seshat fetches metadata and media with PatreonDownloader.
- **Convert** — temporary HLS streams become permanent MP4 files, with available subtitles embedded via FFmpeg.
- **Play** - in-app libmpv playback with resume, caption timing, theater mode, and fullscreen, or in mpv, ffplay, or VLC.
- **Keep** — thumbnails, posters, and remote artwork are cached locally; signed links can expire without breaking the gallery.
- **Customize** - dark and light themes, ten accent colors, auto-updating channels, and a seven-step guided tour.
- **Track** - bookmark videos, continue watching, revisit watch history, and see playback progress on thumbnails.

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
- Bookmarks, watch history, and playback progress are stored in `%APPDATA%\SeshatArchive\library-state.json`, so they survive app updates.
- **Settings > Library > Open folder** reveals the archive in Explorer.
- In-app playback is optional; add `libmpv-2.dll` under `%APPDATA%\SeshatArchive\tools\libmpv`.
- The default archive root is `C:\Patreon`; set `PATREON_DIR` to use another folder.
- Patreon's signed stream URLs expire. Convert HLS streams soon after downloading; the catalog and cached artwork keep working.

## Support

If Seshat has been useful, crypto tips are welcome: [zaps.bio/support/xSx1dS](https://zaps.bio/support/xSx1dS).

## License

Seshat Archive is released under the [MIT License](LICENSE).
