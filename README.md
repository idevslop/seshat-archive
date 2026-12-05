<p align="center">
  <img src="assets/readme/hero.svg" alt="Seshat Archive" width="100%">
</p>

<p align="center">
  <a href="https://github.com/idevslop/seshat-archive/releases/latest">
    <img src="https://img.shields.io/badge/DOWNLOAD-LATEST%20RELEASE-111111?style=for-the-badge&logo=github&logoColor=white" alt="Download the latest release">
  </a>
  <img src="https://img.shields.io/badge/PLATFORM-WINDOWS%2010%2F11-111111?style=for-the-badge" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/BUILT%20WITH-RUST-111111?style=for-the-badge&logo=rust" alt="Built with Rust">
  <img src="https://img.shields.io/badge/LICENSE-MIT-111111?style=for-the-badge" alt="MIT License">
</p>

<p align="center">
  <b>A native Windows app for downloading, archiving, and playing Patreon posts.</b><br>
  <sub>Rust + egui. Local files. No Electron, no server, no telemetry.</sub>
</p>

<p align="center">
  <img src="assets/readme/screens/grid-5.png" alt="Seshat Archive: welcome, gallery, appearance, and player screens" width="82%">
</p>

## What it is

Seshat Archive turns exported Patreon folders into a searchable local library, and can download new creators or posts into it. Downloads use PatreonDownloader with a local, signed-in Chrome profile and no visible Chrome window.

## The archive loop

<p align="center">
  <img src="assets/readme/evidence-flow.svg" alt="Capture, transform, verify, and custody: the Seshat Archive evidence flow" width="100%">
</p>

- **Capture** the source JSON and URL, so the record starts with what actually existed.
- **Transform** HLS streams into MP4 or MKV with FFmpeg, bounded by a timeout and memory limit.
- **Verify** with `ffprobe`, SHA-256, and the source duration before a file is trusted.
- **Custody** records the transform, the human reason (or `unrecorded`), and the last verification time.

## Features

### Library

- Every channel folder becomes a page with banners, avatars, counts, and a tagline.
- Search, filter by videos/images/text, use auto-discovered categories, and sort.
- Bookmark videos, keep watch history, and continue unfinished videos.
- Image posts keep their aspect ratios; layouts resize without zoom jumps.

### Downloads and health

- Paste a creator page or single post URL to archive it.
- Choose **MKV** (lossless remux), **MP4/H.264** (compatibility), or **MP4/H.265** (smaller files) under Settings > Playback, with a batch action for existing videos.
- Install PatreonDownloader and FFmpeg from Settings; sign in to Patreon once.
- A hash-linked download ledger records every attempt and surfaces failures in **Needs attention**, with Retry and Dismiss.
- Failed conversions are quarantined. Partial failures stay visible instead of hiding behind a successful count.
- Each post gets a custody record with source duration, file sizes, SHA-256 hashes, transform details, and an explicit human reason.
- **Verify files** re-reads tracked media. **Deep verify** rebuilds the expected video list from the raw Patreon JSON without trusting the catalog.
- **Settings > Health** also shows stale auto-update channels, attempt counts, and a diagnostics bundle you can copy or export.
- Per-channel options: auto-update, archive-as-MP4, manual update, and deletion.

### Playback

- Embedded libmpv playback with overlay controls, resume, subtitles, and caption timing.
- Theater mode, fullscreen, and an Up next list.
- External playback through mpv, ffplay, or VLC when embedded playback is unavailable.

## Privacy and storage

- The default archive root is `C:\Patreon`; set `PATREON_DIR` to use another folder.
- Settings and state live under `%APPDATA%\SeshatArchive`.
- The ledger, custody manifests, state journal, and verification report are local and labelled `self_attested`: they detect accidental drift, not a compromised process.
- No telemetry or analytics. Network access is limited to Patreon downloads, GitHub update checks, and links you open yourself.

## Install

1. Download `SeshatArchive.exe` from the [latest release](https://github.com/idevslop/seshat-archive/releases/latest).
2. Run it and choose your archive folder under **Settings > Library**.
3. Install PatreonDownloader and FFmpeg under **Settings > Downloads**.
4. Sign in to Patreon when prompted. No installer is required.

## Build

Requirements: **Windows 10/11** and **Rust 1.95+**.

```bat
run.bat
```

Or build a standalone executable:

```bat
build.bat
```

The binary is written to `target\release\SeshatArchive.exe`.

## Notes

- In-app playback is optional; add `libmpv-2.dll` under `%APPDATA%\SeshatArchive\tools\libmpv`.
- MKV preserves all tracks without re-encoding; H.265 is smaller but slower and less compatible; H.264 is the safest choice for sharing.
- Patreon's signed stream URLs expire. Convert HLS streams soon after downloading.
- Run **Settings > Health > Verify files** after moving or restoring a library; the first run establishes the hash baseline.

## Support

If Seshat has been useful, crypto tips are welcome: [zaps.bio/support/xSx1dS](https://zaps.bio/support/xSx1dS). Or via lightning: idevslop@strike.me

## License

Seshat Archive is released under the [MIT License](LICENSE).
