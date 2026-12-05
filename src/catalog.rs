use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Instant;

use image::imageops::FilterType;
use serde_json::Value;

use crate::model::{Catalog, Channel, ImageSource, Post, PostKind};

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "jfif", "webp", "gif"];
const REMOTE_LIMIT: u64 = 8 * 1024 * 1024;

fn get_str(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn get_f64(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

struct ChannelScan {
    pages: Vec<PathBuf>,
    images: Vec<String>,
    names_lower: HashSet<String>,
    description_names_lower: HashSet<String>,
    stream_count: usize,
    archived_count: usize,
}

fn scan_channel(channel_path: &Path) -> ChannelScan {
    let mut pages = Vec::new();
    let mut images = Vec::new();
    let mut names_lower = HashSet::new();
    let mut description_names_lower = HashSet::new();
    let mut archived_count = 0usize;

    if let Ok(entries) = fs::read_dir(channel_path) {
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if is_image(&name) {
                images.push(name.clone());
            }
            if lower.ends_with(".mp4") || lower.ends_with(".mkv") {
                archived_count += 1;
            }
            if lower.starts_with("page_") && lower.ends_with(".json") {
                pages.push(entry.path());
            }
            if lower.ends_with("_description.json") {
                description_names_lower.insert(lower.clone());
            }
            names_lower.insert(lower);
        }
    }

    let mut stream_count = 0usize;
    for name in &names_lower {
        if name.ends_with(".m3u8") {
            let mut archived = String::with_capacity(name.len());
            archived.push_str(&name[..name.len() - 5]);
            archived.push_str(".mp4");
            let mut archived_mkv = String::with_capacity(name.len());
            archived_mkv.push_str(&name[..name.len() - 5]);
            archived_mkv.push_str(".mkv");
            if !names_lower.contains(&archived) && !names_lower.contains(&archived_mkv) {
                stream_count += 1;
            }
        }
    }

    images.sort();
    pages.sort();
    ChannelScan {
        pages,
        images,
        names_lower,
        description_names_lower,
        stream_count,
        archived_count,
    }
}

pub fn discover_channels(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(data_dir) else {
        return Vec::new();
    };
    let mut channels = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let has_pages = fs::read_dir(&path)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|file| {
                let file_name = file.file_name().to_string_lossy().to_lowercase();
                file_name.starts_with("page_") && file_name.ends_with(".json")
            });
        if has_pages {
            channels.push(path);
        }
    }
    channels.sort_by_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    channels
}

fn channel_art(
    channel_path: &Path,
    images: &[String],
    prefixes: &[&str],
    contains: &[&str],
) -> Option<PathBuf> {
    for name in images {
        let lower = name.to_lowercase();
        if prefixes.iter().any(|prefix| lower.starts_with(prefix)) {
            return Some(channel_path.join(name));
        }
    }
    for name in images {
        let lower = name.to_lowercase();
        if contains.iter().any(|token| lower.contains(token)) {
            return Some(channel_path.join(name));
        }
    }
    None
}

fn local_image_index(images: &[String]) -> HashMap<String, Vec<String>> {
    let mut index: HashMap<String, Vec<String>> = HashMap::new();
    for name in images {
        let Some((prefix, _)) = name.split_once('_') else {
            continue;
        };
        if prefix.is_empty() || !prefix.chars().all(|char| char.is_ascii_digit()) {
            continue;
        }
        index
            .entry(prefix.to_owned())
            .or_default()
            .push(name.clone());
    }
    for names in index.values_mut() {
        names.sort_by_key(|name| {
            (
                if name.contains("_post_") { 0 } else { 1 },
                name.len(),
                name.clone(),
            )
        });
    }
    index
}

fn collect_text(node: &Value, out: &mut String) {
    match node.get("type").and_then(Value::as_str) {
        Some("text") => {
            if let Some(text) = node.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
        Some("hardBreak") => out.push('\n'),
        _ => {}
    }
    if let Some(children) = node.get("content").and_then(Value::as_array) {
        for child in children {
            collect_text(child, out);
        }
    }
}

fn doc_to_text(doc: &Value) -> String {
    let mut paragraphs = Vec::new();
    if let Some(blocks) = doc.get("content").and_then(Value::as_array) {
        for block in blocks {
            let mut buf = String::new();
            collect_text(block, &mut buf);
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                paragraphs.push(trimmed.to_owned());
            }
        }
    }
    paragraphs.join("\n\n")
}

fn description_from_attrs(attrs: &Value) -> String {
    if let Some(raw) = attrs.get("content_json_string").and_then(Value::as_str) {
        if let Ok(doc) = serde_json::from_str::<Value>(raw) {
            return doc_to_text(&doc);
        }
    }
    String::new()
}

fn load_descriptions<'a>(
    channel_path: &Path,
    description_names_lower: &HashSet<String>,
    post_ids: impl Iterator<Item = &'a String>,
) -> HashMap<String, String> {
    let files = post_ids
        .filter_map(|post_id| {
            let file_name = format!("{post_id}_description.json");
            description_names_lower
                .contains(&file_name.to_lowercase())
                .then(|| (post_id.clone(), channel_path.join(file_name)))
        })
        .collect::<Vec<_>>();
    if files.is_empty() {
        return HashMap::new();
    }
    let workers = files
        .len()
        .min(
            thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(2)
                .min(4),
        )
        .max(1);
    let chunk = files.len().div_ceil(workers).max(1);
    let descriptions = Mutex::new(HashMap::with_capacity(files.len()));
    let descriptions_ref = &descriptions;
    thread::scope(|scope| {
        for slice in files.chunks(chunk) {
            scope.spawn(move || {
                for (post_id, path) in slice {
                    let Ok(raw) = fs::read_to_string(path) else {
                        continue;
                    };
                    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
                        continue;
                    };
                    let text = doc_to_text(&doc);
                    let mut guard = descriptions_ref
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    guard.insert(post_id.clone(), text);
                }
            });
        }
    });
    descriptions
        .into_inner()
        .unwrap_or_else(|error| error.into_inner())
}

fn cache_is_current(source: &Path, destination: &Path) -> bool {
    let Ok(source_meta) = fs::metadata(source) else {
        return false;
    };
    let Ok(destination_meta) = fs::metadata(destination) else {
        return false;
    };
    destination_meta.len() > 0 && destination_meta.modified().ok() >= source_meta.modified().ok()
}

fn cached_image_ok(path: &Path) -> bool {
    path.is_file() && image::image_dimensions(path).is_ok()
}

fn ensure_image_cache(source: &Path, destination: &Path, width: u32, height: u32) -> bool {
    if cache_is_current(source, destination) {
        return true;
    }
    let Ok(reader) = image::ImageReader::open(source) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    let Ok(image) = reader.decode() else {
        return false;
    };
    if let Some(parent) = destination.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }

    let source_ratio = image.width() as f32 / image.height().max(1) as f32;
    let target_ratio = width as f32 / height.max(1) as f32;
    if (source_ratio - target_ratio).abs() <= 0.02 {
        let resized = image
            .resize_to_fill(width, height, FilterType::Lanczos3)
            .to_rgba8();
        return save_jpeg_atomically(&resized, destination);
    }

    // Preserve the original image and fill the sides with a blurred version of
    // its own colors, so portrait or unusually shaped artwork is not cropped.
    // Blur a small proxy first so first-run cache generation stays fast.
    let proxy_width = (width / 4).max(8);
    let proxy_height = (height / 4).max(8);
    let proxy = image.resize_to_fill(proxy_width, proxy_height, FilterType::Triangle);
    let blurred = image::imageops::blur(&proxy, 5.0);
    let mut canvas = image::imageops::resize(&blurred, width, height, FilterType::Triangle);
    let scale = (width as f32 / image.width().max(1) as f32)
        .min(height as f32 / image.height().max(1) as f32);
    let foreground_width = (image.width() as f32 * scale).round().max(1.0) as u32;
    let foreground_height = (image.height() as f32 * scale).round().max(1.0) as u32;
    let foreground = image.resize_exact(foreground_width, foreground_height, FilterType::Lanczos3);
    let x = ((width.saturating_sub(foreground_width)) / 2) as i64;
    let y = ((height.saturating_sub(foreground_height)) / 2) as i64;
    image::imageops::overlay(&mut canvas, &foreground, x, y);
    save_jpeg_atomically(&canvas, destination)
}

fn ensure_blur_cache(source: &Path, destination: &Path, width: u32, height: u32) -> bool {
    if cache_is_current(source, destination) {
        return true;
    }
    let Ok(reader) = image::ImageReader::open(source) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    let Ok(image) = reader.decode() else {
        return false;
    };
    if let Some(parent) = destination.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let base = image.resize_to_fill(width, height, FilterType::Triangle);
    let blurred = image::imageops::blur(&base, 6.0);
    save_jpeg_atomically(&blurred, destination)
}

fn save_jpeg_atomically(image: &image::RgbaImage, destination: &Path) -> bool {
    let Some(file_name) = destination.file_name() else {
        return false;
    };
    let temporary = destination.with_file_name(format!("{}.tmp.jpg", file_name.to_string_lossy()));
    let rgb = image::DynamicImage::ImageRgba8(image.clone()).to_rgb8();
    if rgb.save(&temporary).is_err() {
        let _ = fs::remove_file(&temporary);
        return false;
    }
    let valid = fs::metadata(&temporary)
        .map(|metadata| metadata.len() > 0)
        .unwrap_or(false);
    if !valid {
        let _ = fs::remove_file(&temporary);
        return false;
    }
    fs::rename(&temporary, destination).is_ok()
}

fn save_dynamic_atomically(image: &image::DynamicImage, destination: &Path) -> bool {
    let Some(file_name) = destination.file_name() else {
        return false;
    };
    let temporary = destination.with_file_name(format!("{}.tmp.jpg", file_name.to_string_lossy()));
    if image.save(&temporary).is_err() {
        let _ = fs::remove_file(&temporary);
        return false;
    }
    let valid = fs::metadata(&temporary)
        .map(|metadata| metadata.len() > 0)
        .unwrap_or(false);
    if !valid {
        let _ = fs::remove_file(&temporary);
        return false;
    }
    fs::rename(&temporary, destination).is_ok()
}

fn needs_card_thumbnail(source: &Path) -> bool {
    let Ok((width, height)) = image::image_dimensions(source) else {
        return false;
    };
    let ratio = width as f32 / height.max(1) as f32;
    (ratio - 16.0 / 9.0).abs() > 0.02
}

fn generate_card_thumbs(jobs: &[(String, PathBuf, PathBuf)]) {
    if jobs.is_empty() {
        return;
    }
    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4)
        .min(4);
    let chunk = jobs.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for slice in jobs.chunks(chunk) {
            scope.spawn(move || {
                for (_, source, destination) in slice {
                    if !cache_is_current(source, destination) {
                        let _ = ensure_image_cache(source, destination, 640, 360);
                    }
                }
            });
        }
    });
}

fn generate_gallery_thumbs(jobs: &[(String, PathBuf, PathBuf)]) {
    if jobs.is_empty() {
        return;
    }
    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4)
        .min(4);
    let chunk = jobs.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for slice in jobs.chunks(chunk) {
            scope.spawn(move || {
                for (_, source, destination) in slice {
                    let _ = ensure_gallery_image(source, destination);
                }
            });
        }
    });
}

fn generate_display_images(jobs: &[(String, PathBuf, PathBuf)]) {
    if jobs.is_empty() {
        return;
    }
    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4)
        .min(4);
    let chunk = jobs.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for slice in jobs.chunks(chunk) {
            scope.spawn(move || {
                for (_, source, destination) in slice {
                    let _ = ensure_display_image(source, destination);
                }
            });
        }
    });
}

fn ensure_display_image(source: &Path, destination: &Path) -> bool {
    if cache_is_current(source, destination) {
        return true;
    }
    let Ok(reader) = image::ImageReader::open(source) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    let Ok(image) = reader.decode() else {
        return false;
    };
    if let Some(parent) = destination.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let display = if image.width() > 1600 || image.height() > 1600 {
        image.resize(1600, 1600, FilterType::Lanczos3)
    } else {
        image
    };
    save_dynamic_atomically(&display, destination)
}

fn ensure_gallery_image(source: &Path, destination: &Path) -> bool {
    if cache_is_current(source, destination) {
        return true;
    }
    let Ok(reader) = image::ImageReader::open(source) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    let Ok(image) = reader.decode() else {
        return false;
    };
    if let Some(parent) = destination.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let max = 720;
    let image = if image.width() > max || image.height() > max {
        image.resize(max, max, FilterType::Lanczos3)
    } else {
        image
    };
    save_jpeg_atomically(&image.to_rgba8(), destination)
}

fn source_or_remote(local: Option<&Path>, remote: &str) -> Option<ImageSource> {
    if let Some(path) = local {
        return Some(ImageSource::Local(path.to_path_buf()));
    }
    if remote.is_empty() {
        None
    } else {
        Some(ImageSource::Remote(remote.to_owned()))
    }
}

struct MirrorJob {
    url: String,
    destination: PathBuf,
}

fn spawn_mirror(jobs: Vec<MirrorJob>) {
    if jobs.is_empty() {
        return;
    }
    thread::spawn(move || {
        for job in jobs {
            if job.destination.exists() {
                continue;
            }
            let Ok(response) = ureq::get(&job.url)
                .set(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
                     AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                )
                .call()
            else {
                continue;
            };
            let mut bytes = Vec::new();
            if response
                .into_reader()
                .take(REMOTE_LIMIT)
                .read_to_end(&mut bytes)
                .is_err()
                || bytes.is_empty()
                || image::load_from_memory(&bytes).is_err()
            {
                continue;
            }
            if let Some(parent) = job.destination.parent() {
                if fs::create_dir_all(parent).is_err() {
                    continue;
                }
            }
            let temporary = job.destination.with_extension("jpg.tmp");
            if fs::write(&temporary, &bytes).is_ok() {
                let _ = fs::rename(&temporary, &job.destination);
                if let Some(id) = job
                    .destination
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| stem.strip_prefix("remote_"))
                {
                    if needs_card_thumbnail(&job.destination) {
                        let thumb = job.destination.with_file_name(format!("thumb_v3_{id}.jpg"));
                        let _ = ensure_image_cache(&job.destination, &thumb, 640, 360);
                    }
                }
            }
        }
    });
}

struct ChannelBuild {
    channel: Channel,
    posts: Vec<Post>,
    mirror_jobs: Vec<MirrorJob>,
}

fn build_channel(channel_path: &Path, cache_dir: &Path) -> Option<ChannelBuild> {
    let channel_id = channel_path.file_name()?.to_string_lossy().to_string();
    let scan = scan_channel(channel_path);
    if scan.pages.is_empty() {
        return None;
    }
    let mut mirror_jobs = Vec::new();

    let mut raw_posts: HashMap<String, Value> = HashMap::new();
    let mut included: HashMap<(String, String), Value> = HashMap::new();
    let pages_count = scan.pages.len();
    for page_path in &scan.pages {
        let Ok(raw) = fs::read_to_string(page_path) else {
            continue;
        };
        let Ok(page) = serde_json::from_str::<Value>(&raw) else {
            eprintln!("could not parse {}", page_path.display());
            continue;
        };
        if let Some(posts) = page.get("data").and_then(Value::as_array) {
            for post in posts {
                let id = post.get("id").and_then(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| value.as_u64().map(|number| number.to_string()))
                });
                if let Some(id) = id {
                    raw_posts.insert(id, post.clone());
                }
            }
        }
        if let Some(items) = page.get("included").and_then(Value::as_array) {
            for item in items {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
                let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                if !kind.is_empty() && !id.is_empty() {
                    included.insert((kind.to_owned(), id.to_owned()), item.clone());
                }
            }
        }
    }

    if raw_posts.is_empty() {
        eprintln!(
            "[seshat] no posts parsed for {} (page files: {})",
            channel_path.display(),
            pages_count
        );
        return None;
    }

    let mut channel_name = channel_id.clone();
    let mut channel_url = String::new();
    let mut remote_avatar = String::new();
    if let Some((_, campaign)) = included.iter().find(|((kind, _), _)| kind == "campaign") {
        let attrs = campaign.get("attributes").unwrap_or(&Value::Null);
        let name = get_str(attrs, "name");
        if !name.is_empty() {
            channel_name = name;
        }
        channel_url = get_str(attrs, "url");
        remote_avatar = get_str(attrs, "avatar_photo_url");
    }

    let handle = if channel_url.is_empty() {
        format!("@{channel_name}")
    } else {
        let tail = channel_url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&channel_name);
        format!("@{tail}")
    };

    let stream_count = scan.stream_count;
    let archived_count = scan.archived_count;
    let avatar_path = channel_art(channel_path, &scan.images, &["0_avatar"], &["avatar"]);
    let banner_path = channel_art(
        channel_path,
        &scan.images,
        &["0_cover", "0_banner"],
        &["banner", "cover"],
    );
    let avatar = source_or_remote(avatar_path.as_deref(), &remote_avatar);
    let banner_size = banner_path
        .as_ref()
        .and_then(|path| image::image_dimensions(path).ok());
    let banner_fill = banner_path.as_ref().and_then(|path| {
        let destination = cache_dir.join(format!("banner_blur_{channel_id}.jpg"));
        ensure_blur_cache(path, &destination, 160, 48).then(|| ImageSource::Local(destination))
    });
    let banner = banner_path.map(ImageSource::Local);

    let images = local_image_index(&scan.images);
    let patron_count = raw_posts
        .values()
        .filter_map(|post| {
            post.get("attributes")
                .and_then(|attrs| attrs.get("patron_count"))
                .and_then(Value::as_u64)
        })
        .max()
        .unwrap_or(0);
    let mut descriptions = load_descriptions(
        channel_path,
        &scan.description_names_lower,
        raw_posts.keys(),
    );
    let mut posts = Vec::new();
    let mut thumb_jobs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut gallery_jobs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut display_jobs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for (post_id, raw_post) in raw_posts {
        let attrs = raw_post.get("attributes").unwrap_or(&Value::Null);
        let post_file = attrs.get("post_file").unwrap_or(&Value::Null);
        let image_attrs = attrs.get("image").unwrap_or(&Value::Null);
        let post_type = get_str(attrs, "post_type");

        let duration = get_f64(post_file, "duration");
        let post_file_url = get_str(post_file, "url");
        let is_video = duration > 0.0 && post_file_url.ends_with(".m3u8");
        let video_name = format!("{post_id}_post_video.m3u8");
        let archived_name = format!("{post_id}_post_video.mp4");
        let archived_mkv_name = format!("{post_id}_post_video.mkv");
        let video_path = if is_video {
            if scan.names_lower.contains(&archived_name.to_lowercase()) {
                Some(channel_path.join(archived_name))
            } else if scan.names_lower.contains(&archived_mkv_name.to_lowercase()) {
                Some(channel_path.join(archived_mkv_name))
            } else if scan.names_lower.contains(&video_name.to_lowercase()) {
                Some(channel_path.join(video_name))
            } else {
                None
            }
        } else {
            None
        };

        let local_names = images.get(&post_id);
        let local_image_name = local_names.and_then(|names| names.first()).cloned();
        let local_image_path = local_image_name.map(|name| channel_path.join(name));
        let has_local_image = local_image_path.is_some();

        let kind = if is_video {
            PostKind::Video
        } else if post_type == "image_file" || (has_local_image && post_type != "text_only") {
            PostKind::Image
        } else {
            PostKind::Text
        };

        let mut thumb_url = get_str(image_attrs, "thumb_url");
        if thumb_url.is_empty() {
            thumb_url = get_str(image_attrs, "url");
        }
        if thumb_url.is_empty() {
            thumb_url = get_str(
                post_file.get("default_thumbnail").unwrap_or(&Value::Null),
                "url",
            );
        }
        let mut large_url = get_str(image_attrs, "large_url");
        if large_url.is_empty() {
            large_url = get_str(image_attrs, "url");
        }

        let cached_remote = cache_dir.join(format!("remote_{post_id}.jpg"));
        let cached_remote_ok = if cached_remote.is_file() {
            if cached_image_ok(&cached_remote) {
                true
            } else {
                let _ = fs::remove_file(&cached_remote);
                false
            }
        } else {
            false
        };
        let local_thumb_source = local_image_path
            .clone()
            .or_else(|| cached_remote_ok.then(|| cached_remote.clone()));
        let thumb = if let Some(source) = &local_thumb_source {
            let thumb_cache = cache_dir.join(format!("thumb_v3_{post_id}.jpg"));
            if cache_is_current(source, &thumb_cache) {
                Some(ImageSource::Local(thumb_cache))
            } else {
                if needs_card_thumbnail(source) {
                    thumb_jobs.push((post_id.clone(), source.clone(), thumb_cache.clone()));
                }
                Some(ImageSource::Local(source.clone()))
            }
        } else {
            if !thumb_url.is_empty() {
                mirror_jobs.push(MirrorJob {
                    url: thumb_url.clone(),
                    destination: cached_remote.clone(),
                });
            }
            source_or_remote(None, &thumb_url)
        };

        let poster = if local_thumb_source.is_some() {
            thumb.clone()
        } else {
            source_or_remote(None, &thumb_url)
        };

        let image = if let Some(path) = &local_image_path {
            let display_cache = cache_dir.join(format!("display_{post_id}.jpg"));
            if cache_is_current(path, &display_cache) {
                Some(ImageSource::Local(display_cache))
            } else {
                display_jobs.push((post_id.clone(), path.clone(), display_cache));
                Some(ImageSource::Local(path.clone()))
            }
        } else if !large_url.is_empty() {
            Some(ImageSource::Remote(large_url))
        } else {
            source_or_remote(None, &thumb_url)
        };
        let gallery = if let Some(path) = &local_image_path {
            let gallery_cache = cache_dir.join(format!("gallery_v1_{post_id}.jpg"));
            if cache_is_current(path, &gallery_cache) {
                Some(ImageSource::Local(gallery_cache))
            } else {
                gallery_jobs.push((post_id.clone(), path.clone(), gallery_cache));
                image.clone()
            }
        } else {
            image.clone()
        };

        let title = {
            let title = get_str(attrs, "title");
            if title.trim().is_empty() {
                "Untitled post".to_owned()
            } else {
                title
            }
        };
        let description = descriptions
            .remove(&post_id)
            .unwrap_or_else(|| description_from_attrs(attrs));
        let episode_number = attrs
            .get("post_metadata")
            .and_then(|metadata| metadata.get("episode_number"))
            .and_then(|value| value.as_u64());
        let episode_label = episode_number
            .map(|number| format!("EP {number}"))
            .unwrap_or_default();
        let published_at = get_str(attrs, "published_at");
        let width = post_file
            .get("width")
            .and_then(Value::as_u64)
            .or_else(|| image_attrs.get("width").and_then(Value::as_u64))
            .unwrap_or(0) as u32;
        let height = post_file
            .get("height")
            .and_then(Value::as_u64)
            .or_else(|| image_attrs.get("height").and_then(Value::as_u64))
            .unwrap_or(0) as u32;
        let dimension_source = local_image_path
            .as_deref()
            .or_else(|| cached_remote_ok.then_some(cached_remote.as_path()));
        let (width, height) = if width == 0 || height == 0 {
            dimension_source
                .and_then(|path| image::image_dimensions(path).ok())
                .filter(|(width, height)| *width > 0 && *height > 0)
                .unwrap_or((width, height))
        } else {
            (width, height)
        };
        let patreon_url = get_str(attrs, "url");
        let search_text = format!(
            "{} {} {} {} {}",
            title.to_lowercase(),
            description.to_lowercase(),
            channel_name.to_lowercase(),
            episode_label.to_lowercase(),
            post_type.to_lowercase()
        );

        posts.push(Post {
            id: post_id,
            channel_id: channel_id.clone(),
            title,
            kind,
            published_at,
            duration,
            episode_label,
            width,
            height,
            thumb,
            poster,
            image,
            gallery,
            video_path,
            description,
            search_text,
            patreon_url,
        });
    }

    generate_card_thumbs(&thumb_jobs);
    let thumb_paths = thumb_jobs
        .iter()
        .map(|(id, _, destination)| (id.as_str(), destination))
        .collect::<HashMap<_, _>>();
    for post in &mut posts {
        if let Some(destination) = thumb_paths.get(post.id.as_str()) {
            if destination.is_file() {
                let thumb = Some(ImageSource::Local((*destination).clone()));
                post.thumb = thumb.clone();
                post.poster = thumb;
            }
        }
    }
    generate_gallery_thumbs(&gallery_jobs);
    let gallery_paths = gallery_jobs
        .iter()
        .map(|(id, _, destination)| (id.as_str(), destination))
        .collect::<HashMap<_, _>>();
    for post in &mut posts {
        if let Some(destination) = gallery_paths.get(post.id.as_str()) {
            if destination.is_file() {
                post.gallery = Some(ImageSource::Local((*destination).clone()));
            }
        }
    }

    generate_display_images(&display_jobs);
    let display_paths = display_jobs
        .iter()
        .map(|(id, _, destination)| (id.as_str(), destination))
        .collect::<HashMap<_, _>>();
    for post in &mut posts {
        if let Some(destination) = display_paths.get(post.id.as_str()) {
            if destination.is_file() {
                post.image = Some(ImageSource::Local((*destination).clone()));
            }
        }
    }

    posts.sort_by(|a, b| b.published_at.cmp(&a.published_at));

    let latest_at = posts
        .first()
        .map(|post| post.published_at.clone())
        .unwrap_or_default();

    let patreon_url = if channel_url.trim().is_empty() {
        let slug = handle.trim_start_matches('@').to_owned();
        if slug.is_empty() || slug.starts_with("user") {
            String::new()
        } else {
            format!("https://www.patreon.com/{slug}")
        }
    } else {
        channel_url
    };
    let channel = Channel {
        id: channel_id,
        name: channel_name,
        handle,
        patreon_url,
        avatar,
        banner,
        banner_fill,
        banner_size,
        patron_count,
        post_count: posts.len(),
        video_count: posts.iter().filter(|post| post.has_video()).count(),
        stream_count,
        archived_count,
        latest_at,
        tagline: "Every premium episode and post, archived.".to_owned(),
    };

    Some(ChannelBuild {
        channel,
        posts,
        mirror_jobs,
    })
}

pub fn load_catalog(data_dir: &Path, cache_dir: &Path) -> Result<Catalog, String> {
    let started = Instant::now();
    if !data_dir.is_dir() {
        return Err(format!(
            "Data folder not found: {}\nSet PATREON_DIR to the folder that contains your channel exports.",
            data_dir.display()
        ));
    }
    fs::create_dir_all(cache_dir)
        .map_err(|error| format!("Could not create cache folder: {error}"))?;

    let channel_paths = discover_channels(data_dir);
    let discovered_ms = started.elapsed().as_millis();
    eprintln!(
        "[seshat] data={} cache={} channel folders={}",
        data_dir.display(),
        cache_dir.display(),
        channel_paths.len()
    );
    if channel_paths.is_empty() {
        return Err(format!(
            "No channel folders with page_*.json were found in {}",
            data_dir.display()
        ));
    }

    let mut builds: Vec<Option<ChannelBuild>> = (0..channel_paths.len()).map(|_| None).collect();
    let workers = channel_paths
        .len()
        .min(
            thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(2)
                .min(4),
        )
        .max(1);
    if workers == 1 {
        for (index, channel_path) in channel_paths.iter().enumerate() {
            builds[index] = build_channel(channel_path, cache_dir);
        }
    } else {
        let next = AtomicUsize::new(0);
        let builds = Mutex::new(&mut builds);
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= channel_paths.len() {
                            break;
                        }
                        let built = build_channel(&channel_paths[index], cache_dir);
                        let mut builds = builds.lock().unwrap_or_else(|error| error.into_inner());
                        builds[index] = built;
                    }
                });
            }
        });
    }

    let mut channels = Vec::new();
    let mut posts = Vec::new();
    let mut mirror_jobs = Vec::new();
    let built_ms = started.elapsed().as_millis();
    for (index, built) in builds.into_iter().enumerate() {
        if let Some(ChannelBuild {
            channel,
            posts: mut channel_posts,
            mirror_jobs: mut channel_jobs,
        }) = built
        {
            eprintln!(
                "[seshat] channel {}: {} posts",
                channel.name,
                channel_posts.len()
            );
            channels.push(channel);
            posts.append(&mut channel_posts);
            mirror_jobs.append(&mut channel_jobs);
        } else {
            eprintln!(
                "[seshat] skipped channel {}",
                channel_paths[index].display()
            );
        }
    }
    posts.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    channels.sort_by(|a, b| {
        b.latest_at
            .cmp(&a.latest_at)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let sorted_ms = started.elapsed().as_millis();

    spawn_mirror(mirror_jobs);
    let catalog = Catalog::new(channels, posts);
    crate::bench_write(
        "bench-catalog-phases.txt",
        &format!(
            "discover_ms={discovered_ms}\nbuild_ms={built_ms}\nsorted_ms={sorted_ms}\ntotal_ms={}\n",
            started.elapsed().as_millis()
        ),
    );
    eprintln!(
        "[seshat] catalog loaded in {:.2}s: {} channels, {} posts",
        started.elapsed().as_secs_f64(),
        catalog.channels.len(),
        catalog.posts.len()
    );

    Ok(catalog)
}
