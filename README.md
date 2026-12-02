<p align="center">
  <img src="assets/banner.svg" alt="Seshat Archive — a native desktop reader for exported Patreon channels" width="100%">
</p>

<p align="center">
  <a href="#overview"><img alt="Rust" src="https://img.shields.io/badge/rust-1.95%2B-0d0d0d?style=flat-square&logo=rust&logoColor=white"></a>
  <a href="#overview"><img alt="egui" src="https://img.shields.io/badge/gui-egui%200.38-1c1c1c?style=flat-square"></a>
  <a href="#requirements"><img alt="Platform" src="https://img.shields.io/badge/platform-windows%2010%2F11-2b2b2b?style=flat-square&logo=windows&logoColor=white"></a>
  <img alt="No webview" src="https://img.shields.io/badge/webview-none-3a3a3a?style=flat-square">
  <img alt="Status" src="https://img.shields.io/badge/status-active-4a4a4a?style=flat-square">
</p>

<p align="center">
  <b>Every downloaded channel, episode, and post — in one native window.</b><br>
  <sub>Seshat Archive reads exported Patreon folders straight from disk and turns them into a fast, monochrome desktop gallery.</sub>
</p>

<p align="center">
  <img src="assets/archive-home.png" alt="Seshat Archive home feed" width="100%">
  <br>
  <sub>Home feed across every channel · demo library with placeholder artwork</sub>
</p>

---

## Overview

**Seshat Archive (native)** is a desktop rewrite of the Seshat Archive web app, built in Rust with [egui](https://github.com/emilk/egui) and [eframe](https://github.com/emilk/egui/tree/master/crates/eframe).

It reads the same exported Patreon folders as the web version — page metadata, Tiptap descriptions, thumbnails, avatars, banners, and HLS playlists — and draws everything natively. There is no browser, no local web server, and no database. Playback is delegated to a real video player, so the gallery stays open while an episode plays.

The name comes from **Seshat**, the Egyptian goddess of writing, records, measurement, and libraries.

| | |
|:--|:--|
| **2,618** lines of Rust | **4** focused modules |
| **0** web runtime | **3** supported players |

---

## Highlights

| | Feature | What it does |
|:--:|:--|:--|
| ▦ | **Native gallery** | A responsive, YouTube-style card grid drawn with egui. No embedded browser. |
| ⛁ | **Multi-channel archive** | Every immediate folder with `page_*.json` files becomes a channel. |
| ⌕ | **Search + filters** | Search titles, descriptions, and channel names; filter All / Videos / Premium / Images / Text. |
| ⇅ | **Sorting** | Newest, oldest, or longest episode. |
| ▶ | **Watch view** | Big poster, metadata, full description, Patreon link, and an *Up next* list from the same channel. |
| ◐ | **Dark & light themes** | Monochrome palettes, toggled from the header. |
| ✦ | **Zero-asset logo** | The seven-pointed star and archive stack are drawn in code — no image needed at runtime. |
| ⛃ | **Artwork cache** | Local posters and mirrored remote Mux thumbnails survive expired image URLs. |
| ↻ | **Rescan on demand** | Refresh the catalog from disk without restarting. |

---

## Screens

<p align="center">
  <img src="assets/archive-grid.png" alt="Episode cards with monochrome placeholder art, episode numbers, durations, and metadata" width="86%">
  <br>
  <sub>Cards carry episode number, duration, channel byline, comments, and publish date.</sub>
</p>

<p align="center">
  <img src="assets/archive-watch.png" alt="Watch view with poster, metadata, description, and Up next" width="100%">
  <br>
  <sub>Watch view · description and the next episodes stay visible while a player runs in its own window.</sub>
</p>

---

## Architecture

```mermaid
%%{init: {'theme': 'neutral'}}%%
flowchart LR
    A["Patreon export folders<br/><code>page_*.json</code>"] --> B["catalog.rs<br/>discover · parse · index"]
    B --> C["Catalog model<br/>channels + posts"]
    C --> D["egui views<br/>home · channels · watch"]
    B --> E[("cache/<br/>thumbs · posters · remote")]
    E --> D
    D --> F["mpv · ffplay · VLC"]
    D --> G["Patreon post link"]
```

The app is deliberately small: `catalog.rs` turns folders into a `Catalog`, `main.rs` owns the egui shell and views, `player.rs` launches an external player, and `model.rs` holds the shared types.

---

## From folder to frame

```mermaid
%%{init: {'theme': 'neutral'}}%%
flowchart TD
    P["page_*.json<br/>posts + included campaigns"] --> M["Title · date · comments<br/>episode number · duration"]
    D["&lt;post_id&gt;_description.json<br/>Tiptap document"] --> T["Plain-text description"]
    I["Local images<br/>&lt;post_id&gt;_post_*"] --> C["640×360 thumbs<br/>1280×720 posters"]
    R["Remote Mux thumbnail URL"] --> C
    V["&lt;post_id&gt;_post_video.m3u8"] --> H["HLS manifest<br/>handed to the player"]
    M --> S["post_card / watch_view"]
    T --> S
    C --> S
    H --> S
```

A post is classified as a **video** when it has a duration and an `.m3u8` file, an **image** when it has local artwork, and a **text post** otherwise. Premium posts are detected from the `[premium]` title tag.

---

## Source map

<p align="center">
  <img src="assets/source-map.svg" alt="Bar chart of Rust source lines by module" width="92%">
</p>

`main.rs` holds the interface, `catalog.rs` the filesystem work, `player.rs` the player hand-off, and `model.rs` the shared data types.

---

## Requirements

| | Requirement |
|:--:|:--|
| 🪟 | **Windows 10 / 11** |
| 🦀 | **Rust 1.95+** — built and tested with Rust 1.99 |
| ▶ | A player for HLS playback: **mpv** (recommended), **ffplay** (ships with ffmpeg), or **VLC** |

The app runs without a player, but the **Play** buttons will report that no player was found.

---

## Run

```bat
run.bat
```

or manually:

```bat
cargo run --release
```

Build a standalone executable:

```bat
build.bat
```

The executable is written to `target\release\seshat-native.exe`.

---

## Data layout

```text
<archive root>\
  <ChannelName>\
    page_1.json … page_N.json        post metadata
    <post_id>_description.json       Tiptap description documents
    <post_id>_post_video.m3u8        HLS master playlists
    0_avatar*.jpg                    channel avatar
    0_cover*/0_banner*               channel banner
    <post_id>_post_*.jpg|png|jfif    post images / thumbnails
```

Every immediate sub-folder containing `page_*.json` files becomes a channel. Point the app anywhere with `PATREON_DIR`; the default root is `E:\Patreon`.

---

## Configuration

| Environment variable | Purpose |
|:--|:--|
| `PATREON_DIR` | Data root. Default: `E:\Patreon` |
| `MPV_PATH` | Explicit path to `mpv.exe` |
| `FFPLAY_PATH` | Explicit path to `ffplay.exe` |
| `VLC_PATH` | Explicit path to `vlc.exe` |

The cache path is resolved from the project directory at build time (`seshat-native\cache`).

---

## Playback

Video playback is delegated to an external player because the archive uses HLS manifests pointing at signed Mux streams.

- **mpv** — started with a protocol whitelist that allows HTTPS and a Patreon `Referer`. Watch-later data is stored in `cache\watch-later`.
- **ffplay** — started with the same protocol whitelist.
- **VLC** — started with a Patreon HTTP referrer.

The player opens in its own window while the gallery stays open, so you can browse the archive and keep episode descriptions visible.

---

## Cache

Thumbnails generated from local images, plus mirrored remote thumbnails, live in `cache\`:

```text
cache\
  thumb_<post_id>.jpg      16:9 card thumbnails
  poster_<post_id>.jpg     larger 16:9 posters
  remote_<post_id>.jpg     mirrored remote Mux thumbnails
  watch-later\             mpv resume data
```

Remote thumbnails are downloaded in the background the first time the app sees them. Later launches serve them from the cache.

---

## Project layout

```text
seshat-native\
  src\
    main.rs        egui shell, header, views, theme
    catalog.rs     folder discovery, JSON parsing, image cache
    player.rs      mpv / ffplay / VLC hand-off
    model.rs       Catalog, Channel, Post, PostKind
  assets\          README artwork and screenshots
  Cargo.toml
  run.bat
  build.bat
```

---

## Notes & limitations

> **Signed links expire.** The stream URLs embedded in archived `.m3u8` files are time-limited. After expiry, videos stop playing while the rest of the archive keeps working. Re-export the posts from Patreon to refresh the signatures. Cached artwork is unaffected.

- The rewrite intentionally does **not** include a webview. The gallery is drawn natively; video playback is handed to mpv, ffplay, or VLC.
- Page metadata and descriptions are read-only. Nothing is written back to the archive.
- The demo screenshots above use a synthetic library with monochrome placeholder artwork.

---

<p align="center">
  <img src="assets/rule.svg" alt="" width="72%">
  <br>
  <sub><b>SESHAT ARCHIVE</b> · native Rust + egui · built for the long tail of the archive</sub>
</p>
