<p align="center">
  <img src="assets/readme/hero.svg" alt="Seshat Archive — the Seal of Seshat, a native Patreon library" width="100%">
</p>

<p align="center">
  <b>YOUR PATREON LIBRARY, MADE NATIVE.</b><br>
  <sub>Seshat Archive downloads the creators you follow, keeps the files on your machine, and turns them into a fast, monochrome desktop library.</sub>
</p>

<p align="center">
  <img src="assets/readme/divider.svg" alt="" width="70%">
</p>

Seshat Archive began as a read-only gallery for exported Patreon folders. This build turns it into a local archiving tool: **fetch creators, convert streams, play episodes in the window, and keep the whole thing on your machine.**

Every folder becomes a channel. Every post becomes a card. Nothing is uploaded.

<p align="center">
  <img src="assets/readme/sec-01.svg" alt="01 — Library" width="100%">
</p>

<p align="center">
  <img src="assets/readme/features.svg" alt="Eight feature cards: native gallery, Patreon ingest, HLS to MP4, in-app player, auto categories, guided tour, themes and accents, local-first" width="100%">
</p>

The gallery is still the heart of the app. Channels carry banners, avatars, categories, and post counts. Search covers titles and descriptions; filters split **All / Videos / Images / Text**; recurring title tags are discovered automatically and promoted to filters. Sorting runs newest, oldest, or longest.

Dark and light themes share the same layout, with **ten accent colors** for selections, links, and active states. The Seal stays white.

<p align="center">
  <img src="assets/readme/screens/welcome.png" alt="First-run welcome screen with no library loaded" width="100%">
  <br>
  <sub>First run — private by default, with a guided tour and a direct path to your first download.</sub>
</p>

<p align="center">
  <img src="assets/readme/screens/settings.png" alt="Settings appearance tab with theme control, ten accent colors, and logo note" width="72%">
  <br>
  <sub>Appearance — dark or light, ten accents, and the Seal in the header and hero.</sub>
</p>

<p align="center">
  <img src="assets/readme/sec-02.svg" alt="02 — Ingest" width="100%">
</p>

<p align="center">
  <img src="assets/readme/pipeline.svg" alt="Pipeline from a Patreon URL through headless sign-in, PatreonDownloader, HLS, FFmpeg, archive folder, catalog, and egui plus libmpv" width="100%">
</p>

**Download from Patreon** accepts a creator page or a single post URL. Sign in once — Seshat opens a dedicated Chrome profile, keeps the session local, and runs later fetches headless in the background.

The app installs **PatreonDownloader** and **FFmpeg** into its own tools folder. Temporary HLS streams are converted to MP4, available subtitles are embedded, and the temporary playlists are removed after a successful conversion. Channel settings add **auto-update**, archival, and deletion.

<p align="center">
  <img src="assets/readme/screens/download.png" alt="Download from Patreon panel with URL field, conversion toggle, and empty channel list" width="72%">
  <br>
  <sub>Ingest — a URL, an optional conversion, and a one-time Patreon sign-in.</sub>
</p>

<p align="center">
  <img src="assets/readme/sec-03.svg" alt="03 — Playback" width="100%">
</p>

<p align="center">
  <img src="assets/readme/player.svg" alt="In-app playback stage with hover controls, seek preview, volume, captions, and fullscreen" width="100%">
</p>

Videos can play **inside Seshat** through libmpv, with hover controls for play, seek, volume, captions, and fullscreen. The player stays in the same window as the archive, so descriptions and the Up Next list remain visible.

If libmpv is unavailable, playback falls back to **mpv, ffplay, or VLC** with a Patreon referer; mpv resume data lives in the cache. Settings > Playback chooses the default player.

<p align="center">
  <img src="assets/readme/sec-04.svg" alt="04 — Identity" width="100%">
</p>

<p align="center">
  <img src="assets/readme/logo-sheet.svg" alt="The Seal of Seshat in full lockup, star app icon, and ASCII symbol versions" width="100%">
</p>

The new mark is the **Seal of Seshat** — a pixel star in a bracket frame, stamped `[R]` and `[01]`. It ships as a full lockup, a square app icon, an ASCII symbol, a Windows `.ico`, and a white GitHub mark. One glyph, three scales, no color required.

<p align="center">
  <img src="assets/readme/sec-05.svg" alt="05 — Build" width="100%">
</p>

<p align="center">
  <img src="assets/readme/source-map.svg" alt="Bar chart of 9,568 lines of Rust across seven modules" width="92%">
</p>

Seshat Archive is **9,568 lines of Rust** across seven focused modules: one shell, one catalog, one downloader, one browser session, one player hand-off, one libmpv bridge, and one model.

<p align="center">
  <img src="assets/readme/setup.svg" alt="Setup requirements, tools Seshat installs, and optional libmpv or external players" width="100%">
</p>

```bat
run.bat
```

or:

```bat
cargo run --release
```

Build a standalone executable with `build.bat`; the binary lands in `target\release\SeshatArchive.exe`.

<details>
<summary><b>Archive layout and environment</b></summary>

```text
<archive root>\
  <ChannelName>\
    page_1.json … page_N.json        post metadata
    <post_id>_description.json       Tiptap description documents
    <post_id>_post_video.m3u8        HLS master playlists
    <post_id>_post_*.mp4             converted videos
    0_avatar*.jpg                    channel avatar
    0_cover*/0_banner*               channel banner
    <post_id>_post_*.jpg|png|jfif    post images / thumbnails
```

```text
PATREON_DIR    archive root        default: C:\Patreon
MPV_PATH       explicit mpv.exe
FFPLAY_PATH    explicit ffplay.exe
VLC_PATH       explicit vlc.exe
```

Settings, tools, the Chrome profile, and the libmpv runtime live under `%APPDATA%\SeshatArchive`. Generated thumbnails, posters, mirrored artwork, and mpv resume data live in `cache\`.

</details>

---

> **Signed links expire.** Patreon's stream URLs are time-limited. Convert temporary HLS streams soon after downloading; the catalog and cached artwork keep working regardless.
>
> **Local-first.** Cookies, tools, settings, and cache stay on this machine. No creator content appears in this README; the screenshots show only the app shell and empty states.

<p align="center">
  <img src="assets/readme/divider.svg" alt="" width="70%">
  <br>
  <b>SESHAT ARCHIVE</b> · RUST + EGUI · LOCAL FIRST
</p>
