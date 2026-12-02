use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::thread;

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

fn get_u64(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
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

fn channel_art(channel_path: &Path, prefixes: &[&str], contains: &[&str]) -> Option<PathBuf> {
    let mut names: Vec<String> = fs::read_dir(channel_path)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| is_image(name))
        .collect();
    names.sort();
    for name in &names {
        let lower = name.to_lowercase();
        if prefixes.iter().any(|prefix| lower.starts_with(prefix)) {
            return Some(channel_path.join(name));
        }
    }
    for name in &names {
        let lower = name.to_lowercase();
        if contains.iter().any(|token| lower.contains(token)) {
            return Some(channel_path.join(name));
        }
    }
    None
}

fn local_image_index(channel_path: &Path) -> HashMap<String, Vec<String>> {
    let mut index: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(entries) = fs::read_dir(channel_path) else {
        return index;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_image(&name) {
            continue;
        }
        let Some((prefix, _)) = name.split_once('_') else {
            continue;
        };
        if prefix.is_empty() || !prefix.chars().all(|char| char.is_ascii_digit()) {
            continue;
        }
        index.entry(prefix.to_owned()).or_default().push(name);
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

fn read_description(channel_path: &Path, post_id: &str, attrs: &Value) -> String {
    let path = channel_path.join(format!("{post_id}_description.json"));
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
            return doc_to_text(&doc);
        }
    }
    if let Some(raw) = attrs.get("content_json_string").and_then(Value::as_str) {
        if let Ok(doc) = serde_json::from_str::<Value>(raw) {
            return doc_to_text(&doc);
        }
    }
    String::new()
}

fn cache_is_current(source: &Path, destination: &Path) -> bool {
    let Ok(source_meta) = fs::metadata(source) else {
        return false;
    };
    let Ok(destination_meta) = fs::metadata(destination) else {
        return false;
    };
    destination_meta.modified().ok() >= source_meta.modified().ok()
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
    let resized = image.resize_to_fill(width, height, FilterType::Lanczos3);
    resized.save(destination).is_ok()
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
            }
        }
    });
}

fn build_channel(
    channel_path: &Path,
    cache_dir: &Path,
    mirror_jobs: &mut Vec<MirrorJob>,
) -> Option<(Channel, Vec<Post>)> {
    let channel_id = channel_path.file_name()?.to_string_lossy().to_string();
    let pages = fs::read_dir(channel_path)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .map(|name| {
                    let name = name.to_string_lossy().to_lowercase();
                    name.starts_with("page_") && name.ends_with(".json")
                })
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();

    let mut raw_posts: HashMap<String, Value> = HashMap::new();
    let mut included: HashMap<(String, String), Value> = HashMap::new();
    let pages_count = pages.len();
    for page_path in pages {
        let Ok(raw) = fs::read_to_string(&page_path) else {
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

    let avatar_path = channel_art(channel_path, &["0_avatar"], &["avatar"]);
    let banner_path = channel_art(channel_path, &["0_cover", "0_banner"], &["banner", "cover"]);
    let avatar = source_or_remote(avatar_path.as_deref(), &remote_avatar);
    let banner = banner_path.map(ImageSource::Local);

    let images = local_image_index(channel_path);
    let patron_count = raw_posts
        .values()
        .filter_map(|post| {
            post.get("attributes")
                .and_then(|attrs| attrs.get("patron_count"))
                .and_then(Value::as_u64)
        })
        .max()
        .unwrap_or(0);
    let mut posts = Vec::new();
    for (post_id, raw_post) in raw_posts {
        let attrs = raw_post.get("attributes").unwrap_or(&Value::Null);
        let post_file = attrs.get("post_file").unwrap_or(&Value::Null);
        let image_attrs = attrs.get("image").unwrap_or(&Value::Null);
        let post_type = get_str(attrs, "post_type");

        let duration = get_f64(post_file, "duration");
        let post_file_url = get_str(post_file, "url");
        let is_video = duration > 0.0 && post_file_url.ends_with(".m3u8");
        let video_name = format!("{post_id}_post_video.m3u8");
        let video_candidate = channel_path.join(&video_name);
        let video_path = if is_video && video_candidate.is_file() {
            Some(video_candidate)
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
        let thumb = if let Some(path) = &local_image_path {
            let thumb_cache = cache_dir.join(format!("thumb_{post_id}.jpg"));
            if ensure_image_cache(path, &thumb_cache, 640, 360) {
                Some(ImageSource::Local(thumb_cache))
            } else {
                Some(ImageSource::Local(path.clone()))
            }
        } else if cached_remote_ok {
            Some(ImageSource::Local(cached_remote.clone()))
        } else {
            if !thumb_url.is_empty() {
                mirror_jobs.push(MirrorJob {
                    url: thumb_url.clone(),
                    destination: cached_remote.clone(),
                });
            }
            source_or_remote(None, &thumb_url)
        };

        let poster = if let Some(path) = &local_image_path {
            let poster_cache = cache_dir.join(format!("poster_{post_id}.jpg"));
            if ensure_image_cache(path, &poster_cache, 1280, 720) {
                Some(ImageSource::Local(poster_cache))
            } else {
                Some(ImageSource::Local(path.clone()))
            }
        } else if cached_remote_ok {
            Some(ImageSource::Local(cached_remote))
        } else {
            source_or_remote(None, &thumb_url)
        };

        let image = if let Some(path) = local_image_path {
            Some(ImageSource::Local(path))
        } else if !large_url.is_empty() {
            Some(ImageSource::Remote(large_url))
        } else {
            source_or_remote(None, &thumb_url)
        };

        let title = {
            let title = get_str(attrs, "title");
            if title.trim().is_empty() {
                "Untitled post".to_owned()
            } else {
                title
            }
        };
        let description = read_description(channel_path, &post_id, attrs);
        let episode_number = attrs
            .get("post_metadata")
            .and_then(|metadata| metadata.get("episode_number"))
            .and_then(|value| value.as_u64());
        let episode_label = episode_number
            .map(|number| format!("EP {number}"))
            .unwrap_or_default();
        let published_at = get_str(attrs, "published_at");
        let comment_count = get_u64(attrs, "comment_count");
        let is_premium = title.to_lowercase().contains("[premium]");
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
            comment_count,
            duration,
            episode_label,
            thumb,
            poster,
            image,
            video_path,
            description,
            is_premium,
            search_text,
            patreon_url,
        });
    }

    posts.sort_by(|a, b| b.published_at.cmp(&a.published_at));

    let latest_at = posts
        .first()
        .map(|post| post.published_at.clone())
        .unwrap_or_default();

    let channel = Channel {
        id: channel_id,
        name: channel_name,
        handle,
        avatar,
        banner,
        patron_count,
        post_count: posts.len(),
        video_count: posts.iter().filter(|post| post.has_video()).count(),
        latest_at,
        tagline: "Every premium episode and post, archived.".to_owned(),
    };

    Some((channel, posts))
}

pub fn load_catalog(data_dir: &Path, cache_dir: &Path) -> Result<Catalog, String> {
    if !data_dir.is_dir() {
        return Err(format!(
            "Data folder not found: {}\nSet PATREON_DIR to the folder that contains your channel exports.",
            data_dir.display()
        ));
    }
    fs::create_dir_all(cache_dir)
        .map_err(|error| format!("Could not create cache folder: {error}"))?;

    let channel_paths = discover_channels(data_dir);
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

    let mut channels = Vec::new();
    let mut posts = Vec::new();
    let mut mirror_jobs = Vec::new();
    for channel_path in channel_paths {
        let built = build_channel(&channel_path, cache_dir, &mut mirror_jobs);
        if let Some((channel, mut channel_posts)) = built {
            eprintln!(
                "[seshat] channel {}: {} posts",
                channel.name,
                channel_posts.len()
            );
            channels.push(channel);
            posts.append(&mut channel_posts);
        } else {
            eprintln!("[seshat] skipped channel {}", channel_path.display());
        }
    }
    posts.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    channels.sort_by(|a, b| {
        b.latest_at
            .cmp(&a.latest_at)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    spawn_mirror(mirror_jobs);

    Ok(Catalog { channels, posts })
}
