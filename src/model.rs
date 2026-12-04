use std::path::PathBuf;

use url::Url;

#[derive(Clone, Debug)]
pub enum ImageSource {
    Local(PathBuf),
    Remote(String),
}

impl ImageSource {
    pub fn uri(&self) -> String {
        match self {
            Self::Local(path) => Url::from_file_path(path)
                .map(|url| url.to_string())
                .unwrap_or_default(),
            Self::Remote(url) => url.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostKind {
    Video,
    Image,
    Text,
}

impl PostKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Image => "Image post",
            Self::Text => "Text post",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub patreon_url: String,
    pub avatar: Option<ImageSource>,
    pub banner: Option<ImageSource>,
    pub banner_fill: Option<ImageSource>,
    pub banner_size: Option<(u32, u32)>,
    pub patron_count: u64,
    pub post_count: usize,
    pub video_count: usize,
    pub stream_count: usize,
    pub archived_count: usize,
    pub latest_at: String,
    pub tagline: String,
}

#[derive(Clone, Debug)]
pub struct Post {
    pub id: String,
    pub channel_id: String,
    pub title: String,
    pub kind: PostKind,
    pub published_at: String,
    pub duration: f64,
    pub episode_label: String,
    pub width: u32,
    pub height: u32,
    pub thumb: Option<ImageSource>,
    pub poster: Option<ImageSource>,
    pub image: Option<ImageSource>,
    pub gallery: Option<ImageSource>,
    pub video_path: Option<PathBuf>,
    pub description: String,
    pub search_text: String,
    pub patreon_url: String,
}

impl Post {
    pub fn has_video(&self) -> bool {
        self.kind == PostKind::Video && self.video_path.is_some()
    }

    pub fn duration_label(&self) -> String {
        if self.duration <= 0.0 {
            return String::new();
        }
        let total = self.duration.round() as u64;
        let hours = total / 3600;
        let minutes = (total % 3600) / 60;
        let seconds = total % 60;
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes}:{seconds:02}")
        }
    }

    pub fn badge(&self) -> String {
        if self.has_video() {
            self.duration_label()
        } else {
            match self.kind {
                PostKind::Image => "IMAGE".to_owned(),
                PostKind::Text => "POST".to_owned(),
                PostKind::Video => "VIDEO".to_owned(),
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub channels: Vec<Channel>,
    pub posts: Vec<Post>,
}

impl Catalog {
    pub fn channel(&self, id: &str) -> Option<&Channel> {
        self.channels.iter().find(|channel| channel.id == id)
    }

    pub fn post(&self, id: &str) -> Option<&Post> {
        self.posts.iter().find(|post| post.id == id)
    }

    pub fn channel_for_post(&self, post: &Post) -> Option<&Channel> {
        self.channel(&post.channel_id)
    }

    pub fn videos(&self) -> impl Iterator<Item = &Post> {
        self.posts.iter().filter(|post| post.has_video())
    }
}
