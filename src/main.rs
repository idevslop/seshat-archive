#![windows_subsystem = "windows"]

mod catalog;
mod model;
mod player;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Margin, OpenUrl, Pos2, Rect, RichText,
    ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Theme, Ui, Vec2,
};
use model::{Catalog, Channel, ImageSource, Post, PostKind};
use player::PlayerKind;

const ACCENT: Color32 = Color32::from_rgb(235, 235, 235);
const DARK_BG: Color32 = Color32::from_rgb(15, 15, 15);
const DARK_SURFACE: Color32 = Color32::from_rgb(33, 33, 33);
const DARK_SURFACE_2: Color32 = Color32::from_rgb(42, 42, 42);

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([1060.0, 680.0])
            .with_maximized(true)
            .with_title("Seshat Archive"),
        ..Default::default()
    };
    eframe::run_native(
        "Seshat Archive",
        options,
        Box::new(|cc| Ok(Box::new(SeshatApp::new(cc)))),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum View {
    Home,
    Channels,
    Channel(String),
    Watch(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Videos,
    Premium,
    Images,
    Text,
}

impl Filter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Videos,
        Self::Premium,
        Self::Images,
        Self::Text,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Videos => "Videos",
            Self::Premium => "Premium",
            Self::Images => "Images",
            Self::Text => "Text posts",
        }
    }

    fn matches(self, post: &Post) -> bool {
        match self {
            Self::All => true,
            Self::Videos => post.has_video(),
            Self::Premium => post.is_premium,
            Self::Images => post.kind == PostKind::Image,
            Self::Text => post.kind == PostKind::Text,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Newest,
    Oldest,
    Longest,
}

impl Sort {
    const ALL: [Self; 3] = [Self::Newest, Self::Oldest, Self::Longest];

    fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest first",
            Self::Oldest => "Oldest first",
            Self::Longest => "Longest",
        }
    }
}

struct SeshatApp {
    catalog: Catalog,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    view: View,
    filter: Filter,
    sort: Sort,
    search: String,
    dark: bool,
    player: Option<PlayerKind>,
    notice: Option<(String, Instant)>,
    error: Option<String>,
    last_physical_width: f32,
}

impl SeshatApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        Self::apply_theme(&cc.egui_ctx, true);

        let data_dir = std::env::var_os("PATREON_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"E:\Patreon"));
        let cache_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("cache");
        let player = player::find_player();

        let (catalog, error) = match catalog::load_catalog(&data_dir, &cache_dir) {
            Ok(catalog) => (catalog, None),
            Err(error) => (Catalog::default(), Some(error)),
        };

        Self {
            catalog,
            data_dir,
            cache_dir,
            view: View::Home,
            filter: Filter::All,
            sort: Sort::Newest,
            search: String::new(),
            dark: true,
            player,
            notice: None,
            error,
            last_physical_width: 0.0,
        }
    }

    fn apply_theme(ctx: &egui::Context, dark: bool) {
        let theme = if dark { Theme::Dark } else { Theme::Light };
        let mut style = (*ctx.style_of(theme)).clone();
        style.spacing.item_spacing = Vec2::new(9.0, 7.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style
            .text_styles
            .insert(egui::TextStyle::Heading, FontId::proportional(28.0));
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, FontId::proportional(11.5));

        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        if dark {
            visuals.panel_fill = DARK_BG;
            visuals.window_fill = Color32::from_rgb(18, 18, 18);
            visuals.extreme_bg_color = Color32::from_rgb(28, 28, 28);
            visuals.faint_bg_color = Color32::from_rgb(22, 22, 22);
            visuals.override_text_color = Some(Color32::from_rgb(241, 241, 241));
            visuals.widgets.noninteractive.bg_fill = DARK_BG;
            visuals.widgets.inactive.bg_fill = DARK_SURFACE;
            visuals.widgets.hovered.bg_fill = DARK_SURFACE_2;
            visuals.widgets.active.bg_fill = Color32::from_rgb(70, 70, 70);
        } else {
            visuals.panel_fill = Color32::WHITE;
            visuals.window_fill = Color32::from_rgb(249, 249, 249);
            visuals.extreme_bg_color = Color32::from_rgb(242, 242, 242);
            visuals.faint_bg_color = Color32::from_rgb(249, 249, 249);
            visuals.override_text_color = Some(Color32::from_rgb(15, 15, 15));
            visuals.widgets.noninteractive.bg_fill = Color32::WHITE;
            visuals.widgets.inactive.bg_fill = Color32::from_rgb(242, 242, 242);
            visuals.widgets.hovered.bg_fill = Color32::from_rgb(233, 233, 233);
            visuals.widgets.active.bg_fill = Color32::from_rgb(205, 205, 205);
        }
        visuals.selection.bg_fill = if dark {
            Color32::from_rgb(62, 62, 62)
        } else {
            Color32::from_rgb(218, 218, 218)
        };
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.hyperlink_color = if dark {
            Color32::from_rgb(230, 230, 230)
        } else {
            Color32::from_rgb(25, 25, 25)
        };
        visuals.widgets.inactive.corner_radius = 8.0.into();
        visuals.widgets.hovered.corner_radius = 8.0.into();
        visuals.widgets.active.corner_radius = 8.0.into();
        style.visuals = visuals;
        ctx.set_style_of(theme, style);
        ctx.set_theme(theme);
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.notice = Some((message.into(), Instant::now()));
    }

    fn reload(&mut self, announce: bool) {
        match catalog::load_catalog(&self.data_dir, &self.cache_dir) {
            Ok(catalog) => {
                let channels = catalog.channels.len();
                let posts = catalog.posts.len();
                self.catalog = catalog;
                self.error = None;
                if announce {
                    self.notify(format!(
                        "Rescanned: {channels} {} · {posts} posts",
                        if channels == 1 { "channel" } else { "channels" }
                    ));
                }
            }
            Err(error) => {
                self.error = Some(error.clone());
                self.notify(error);
            }
        }
    }

    fn set_view(&mut self, view: View) {
        let entering_channels = matches!(view, View::Channels) && self.view != View::Channels;
        self.view = view;
        if entering_channels {
            self.reload(false);
        }
    }

    fn view_key(&self) -> String {
        match &self.view {
            View::Home => "home".to_owned(),
            View::Channels => "channels".to_owned(),
            View::Channel(id) => format!("channel:{id}"),
            View::Watch(id) => format!("watch:{id}"),
        }
    }

    fn active_channel_id(&self) -> Option<String> {
        match &self.view {
            View::Channel(id) => Some(id.clone()),
            View::Watch(id) => self.catalog.post(id).map(|post| post.channel_id.clone()),
            _ => None,
        }
    }

    fn filtered_posts(&self, channel_id: Option<&str>) -> Vec<Post> {
        let tokens = self
            .search
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();

        let mut posts = self
            .catalog
            .posts
            .iter()
            .filter(|post| channel_id.is_none_or(|id| post.channel_id == id))
            .filter(|post| self.filter.matches(post))
            .filter(|post| tokens.iter().all(|token| post.search_text.contains(token)))
            .cloned()
            .collect::<Vec<_>>();

        match self.sort {
            Sort::Newest => posts.sort_by(|a, b| b.published_at.cmp(&a.published_at)),
            Sort::Oldest => posts.sort_by(|a, b| a.published_at.cmp(&b.published_at)),
            Sort::Longest => posts.sort_by(|a, b| {
                b.duration
                    .partial_cmp(&a.duration)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.published_at.cmp(&a.published_at))
            }),
        }
        posts
    }

    fn play_post(&mut self, post_id: &str) {
        let Some(post) = self.catalog.post(post_id).cloned() else {
            return;
        };
        let Some(player) = self.player.clone() else {
            self.notify("No video player found. Install mpv, ffplay, or VLC.");
            return;
        };
        let watch_dir = self.cache_dir.join("watch-later");
        match player::play(&post, &player, &watch_dir) {
            Ok(()) => self.notify(format!("Opening {}...", player.name())),
            Err(error) => self.notify(error),
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let available = ui.available_width();
        let max_width = 1660.0;
        let pad = ((available - max_width) / 2.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(available.min(max_width));
                self.header_inner(ui);
            });
        });
    }

    fn header_inner(&mut self, ui: &mut Ui) {
        let mut next_view = None;
        let mut toggle_theme = false;

        ui.horizontal(|ui| {
            let (logo_rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(logo_rect, 9.0, Color32::from_rgb(13, 13, 13));
            painter.rect_stroke(
                logo_rect.shrink(0.5),
                9.0,
                Stroke::new(1.0, Color32::from_white_alpha(22)),
                StrokeKind::Inside,
            );
            paint_logo(painter, logo_rect.shrink(5.0), Color32::WHITE);

            ui.add_space(1.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(
                    RichText::new("Seshat").size(22.0).strong(),
                ));
                ui.add(egui::Label::new(
                    RichText::new("ARCHIVE")
                        .size(9.0)
                        .strong()
                        .color(ui.visuals().weak_text_color()),
                ));
            });

            ui.add_space(22.0);
            let search_width = (ui.available_width() - 120.0).clamp(240.0, 560.0);
            let search = ui.add_sized(
                [search_width, 34.0],
                TextEdit::singleline(&mut self.search)
                    .hint_text("Search the archive")
                    .margin(Margin::symmetric(12, 8))
                    .align(Align2::LEFT_CENTER),
            );
            if search.changed() && !matches!(self.view, View::Home | View::Channel(_)) {
                next_view = Some(View::Home);
            }
            if !self.search.is_empty() && ui.small_button("Clear").clicked() {
                self.search.clear();
                next_view = Some(View::Home);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(if self.dark { "Light" } else { "Dark" })
                    .on_hover_text("Toggle theme")
                    .clicked()
                {
                    toggle_theme = true;
                }
            });
        });

        ui.add_space(5.0);
        let current_view = self.view.clone();
        let active_channel = self.active_channel_id();
        ScrollArea::horizontal()
            .id_salt("channel-tabs")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if nav_tab(ui, "Home", current_view == View::Home, None).clicked() {
                        next_view = Some(View::Home);
                    }
                    if nav_tab(ui, "Channels", current_view == View::Channels, None).clicked() {
                        next_view = Some(View::Channels);
                    }
                    if !self.catalog.channels.is_empty() {
                        ui.add_space(4.0);
                        ui.add(egui::Separator::default().vertical());
                    }
                    for channel in &self.catalog.channels {
                        let selected = active_channel.as_deref() == Some(channel.id.as_str());
                        if nav_tab(ui, &channel.name, selected, channel.avatar.as_ref()).clicked() {
                            next_view = Some(View::Channel(channel.id.clone()));
                        }
                    }
                });
            });

        ui.add_space(4.0);
        let bottom = ui.max_rect().bottom();
        ui.painter().hline(
            ui.max_rect().x_range(),
            bottom,
            Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        );

        if let Some(view) = next_view {
            self.set_view(view);
        }
        if toggle_theme {
            self.dark = !self.dark;
            Self::apply_theme(ui.ctx(), self.dark);
        }
    }

    fn home(&mut self, ui: &mut Ui) {
        if self.search.is_empty() {
            self.archive_hero(ui);
        }

        self.toolbar(ui, "Latest");
        let posts = self.filtered_posts(None);
        let mut open = None;
        self.render_grid(ui, &posts, &mut open);
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        self.footer(ui);
    }

    fn archive_hero(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let height = 214.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 16.0, Color32::from_rgb(16, 16, 16));
        painter.circle_filled(
            Pos2::new(rect.right() - 110.0, rect.top() + 20.0),
            170.0,
            Color32::from_white_alpha(18),
        );
        painter.circle_filled(
            Pos2::new(rect.left() + 50.0, rect.bottom() + 30.0),
            140.0,
            Color32::from_white_alpha(8),
        );
        painter.rect_stroke(
            rect,
            16.0,
            Stroke::new(1.0, Color32::from_white_alpha(18)),
            StrokeKind::Inside,
        );

        let logo_center = Pos2::new(rect.left() + 88.0, rect.center().y - 4.0);
        painter.circle_filled(logo_center, 49.0, Color32::from_rgb(9, 9, 9));
        painter.circle_stroke(logo_center, 49.0, Stroke::new(2.5, Color32::WHITE));
        paint_logo(
            &painter,
            Rect::from_center_size(logo_center, Vec2::new(56.0, 56.0)),
            Color32::WHITE,
        );

        let text_x = rect.left() + 166.0;
        painter.text(
            Pos2::new(text_x, rect.top() + 57.0),
            Align2::LEFT_TOP,
            "Seshat Archive",
            FontId::proportional(38.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(text_x, rect.top() + 106.0),
            Align2::LEFT_TOP,
            "Every downloaded channel, episode, and post — in one place.",
            FontId::proportional(14.0),
            Color32::from_white_alpha(196),
        );

        let video_count = self.catalog.videos().count();
        let mut chip_x = text_x;
        for label in [
            format!(
                "{} {}",
                self.catalog.channels.len(),
                if self.catalog.channels.len() == 1 {
                    "channel"
                } else {
                    "channels"
                }
            ),
            format!("{video_count} videos"),
            format!("{} posts", self.catalog.posts.len()),
        ] {
            chip_x += paint_pill(&painter, Pos2::new(chip_x, rect.top() + 139.0), &label) + 7.0;
        }

        if width > 860.0 {
            let button_rect = Rect::from_min_size(
                Pos2::new(rect.right() - 198.0, rect.center().y - 21.0),
                Vec2::new(174.0, 42.0),
            );
            let button = egui::Button::new(
                RichText::new("Browse channels")
                    .strong()
                    .color(Color32::BLACK),
            )
            .fill(Color32::WHITE)
            .corner_radius(21.0)
            .min_size(Vec2::new(174.0, 42.0));
            if ui.place(button_rect, button).clicked() {
                self.set_view(View::Channels);
            }
        }
    }

    fn channel_view(&mut self, ui: &mut Ui, channel_id: &str) {
        let Some(channel) = self.catalog.channel(channel_id).cloned() else {
            ui.label("That channel is no longer in the archive.");
            return;
        };

        self.channel_hero(ui, &channel);
        self.toolbar(ui, "Latest from this channel");
        let posts = self.filtered_posts(Some(channel_id));
        let mut open = None;
        self.render_grid(ui, &posts, &mut open);
        if let Some(id) = open {
            self.set_view(View::Watch(id));
        }
        self.footer(ui);
    }

    fn channel_hero(&mut self, ui: &mut Ui, channel: &Channel) {
        let width = ui.available_width();
        let height = 200.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 16.0, Color32::from_rgb(20, 20, 20));
        if let Some(banner) = &channel.banner {
            paint_image(ui, rect, banner, 16.0);
            painter.rect_filled(rect, 16.0, Color32::from_black_alpha(130));
        } else {
            painter.circle_filled(
                Pos2::new(rect.right() - 130.0, rect.top() + 16.0),
                180.0,
                Color32::from_white_alpha(16),
            );
        }
        painter.rect_stroke(
            rect,
            16.0,
            Stroke::new(1.0, Color32::from_white_alpha(20)),
            StrokeKind::Inside,
        );

        let avatar_rect = Rect::from_center_size(
            Pos2::new(rect.left() + 78.0, rect.center().y),
            Vec2::new(86.0, 86.0),
        );
        paint_avatar(ui, avatar_rect, channel);

        let text_x = rect.left() + 146.0;
        ui.painter().text(
            Pos2::new(text_x, rect.top() + 48.0),
            Align2::LEFT_TOP,
            &channel.name,
            FontId::proportional(34.0),
            Color32::WHITE,
        );
        ui.painter().text(
            Pos2::new(text_x, rect.top() + 92.0),
            Align2::LEFT_TOP,
            &channel.tagline,
            FontId::proportional(14.0),
            Color32::from_white_alpha(196),
        );

        let mut chip_x = text_x;
        for label in [
            format!("{} videos", channel.video_count),
            format!("{} posts", channel.post_count),
            format!("{} patrons", format_count(channel.patron_count)),
        ] {
            chip_x += paint_pill(&painter, Pos2::new(chip_x, rect.top() + 119.0), &label) + 7.0;
        }

        if let Some(latest) = self
            .catalog
            .posts
            .iter()
            .find(|post| post.channel_id == channel.id && post.has_video())
            .cloned()
        {
            if width > 800.0 {
                let button_rect = Rect::from_min_size(
                    Pos2::new(rect.right() - 178.0, rect.center().y - 21.0),
                    Vec2::new(154.0, 42.0),
                );
                let button =
                    egui::Button::new(RichText::new("Play latest").strong().color(Color32::BLACK))
                        .fill(Color32::WHITE)
                        .corner_radius(21.0)
                        .min_size(Vec2::new(154.0, 42.0));
                if ui.place(button_rect, button).clicked() {
                    self.play_post(&latest.id);
                }
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, section: &str) {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            for filter in Filter::ALL {
                if ui
                    .add(
                        egui::Button::new(filter.label())
                            .selected(self.filter == filter)
                            .frame(false)
                            .corner_radius(8.0)
                            .min_size(Vec2::new(0.0, 32.0)),
                    )
                    .clicked()
                {
                    self.filter = filter;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(self.sort.label())
                    .show_ui(ui, |ui| {
                        for sort in Sort::ALL {
                            ui.selectable_value(&mut self.sort, sort, sort.label());
                        }
                    });
            });
        });
        ui.add_space(9.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(section).size(20.0).strong()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let count = self
                    .filtered_posts(match &self.view {
                        View::Channel(id) => Some(id.as_str()),
                        _ => None,
                    })
                    .len();
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{count} {}",
                        if count == 1 { "post" } else { "posts" }
                    ))
                    .size(12.0)
                    .color(ui.visuals().weak_text_color()),
                ));
            });
        });
        ui.add_space(7.0);
    }

    fn render_grid(&self, ui: &mut Ui, posts: &[Post], open: &mut Option<String>) {
        if posts.is_empty() {
            Frame::NONE
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(14.0)
                .inner_margin(Margin::symmetric(24, 60))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(
                            RichText::new("No posts found").size(18.0).strong(),
                        ));
                        ui.add(egui::Label::new(
                            RichText::new(if self.search.is_empty() {
                                "There are no posts in this filter."
                            } else {
                                "Nothing matches your search."
                            })
                            .color(ui.visuals().weak_text_color()),
                        ));
                    });
                });
            return;
        }

        let width = ui.available_width();
        let min_card = 290.0;
        let gap = 16.0;
        let columns = (((width + gap) / (min_card + gap)).floor() as usize).clamp(1, 4);
        let card_width = ((width - gap * (columns.saturating_sub(1)) as f32) / columns as f32)
            .floor()
            .max(220.0);

        egui::Grid::new("post-grid")
            .num_columns(columns)
            .spacing([gap, 18.0])
            .show(ui, |ui| {
                for (index, post) in posts.iter().enumerate() {
                    let channel = self.catalog.channel_for_post(post);
                    if post_card(ui, post, channel, card_width) {
                        *open = Some(post.id.clone());
                    }
                    if (index + 1) % columns == 0 {
                        ui.end_row();
                    }
                }
            });
    }

    fn channels_view(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let mut rescan = false;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new("Channels").size(34.0).strong(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Rescan folders").clicked() {
                    rescan = true;
                }
            });
        });
        ui.add_space(12.0);

        if self.catalog.channels.is_empty() {
            Frame::NONE
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(14.0)
                .inner_margin(Margin::symmetric(24, 55))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(
                            RichText::new("No channels yet").size(18.0).strong(),
                        ));
                        ui.add(egui::Label::new(
                            RichText::new(
                                r"Add an export folder with page_*.json files to E:\Patreon, then rescan.",
                            )
                            .color(ui.visuals().weak_text_color()),
                        ));
                    });
                });
            self.footer(ui);
            if rescan {
                self.reload(true);
            }
            return;
        }

        let width = ui.available_width();
        let min_card = 360.0;
        let gap = 18.0;
        let columns = (((width + gap) / (min_card + gap)).floor() as usize).clamp(1, 3);
        let card_width = ((width - gap * (columns.saturating_sub(1)) as f32) / columns as f32)
            .floor()
            .max(300.0);

        let channels = self.catalog.channels.clone();
        let mut next_view = None;
        egui::Grid::new("channel-grid")
            .num_columns(columns)
            .spacing([gap, 18.0])
            .show(ui, |ui| {
                for (index, channel) in channels.iter().enumerate() {
                    let latest = self
                        .catalog
                        .posts
                        .iter()
                        .filter(|post| post.channel_id == channel.id)
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>();
                    if channel_card(ui, channel, &latest, card_width) {
                        next_view = Some(View::Channel(channel.id.clone()));
                    }
                    if (index + 1) % columns == 0 {
                        ui.end_row();
                    }
                }
            });

        self.footer(ui);
        if let Some(view) = next_view {
            self.set_view(view);
        }
        if rescan {
            self.reload(true);
        }
    }

    fn watch_view(&mut self, ui: &mut Ui, post_id: &str) {
        let Some(post) = self.catalog.post(post_id).cloned() else {
            ui.label("That post is no longer in the archive.");
            return;
        };
        let channel = self.catalog.channel_for_post(&post).cloned();
        let up_next = self
            .catalog
            .posts
            .iter()
            .filter(|item| {
                item.channel_id == post.channel_id && item.has_video() && item.id != post.id
            })
            .take(12)
            .cloned()
            .collect::<Vec<_>>();

        let width = ui.available_width();
        let stacked = width < 980.0;
        let main_width = if stacked { width } else { width - 382.0 };
        let mut next_view = None;
        let mut play = false;

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(main_width, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_max_width(main_width);
                    if self.watch_media(ui, &post) {
                        play = true;
                    }
                    ui.add_space(12.0);
                    ui.add(egui::Label::new(
                        RichText::new(&post.title).size(24.0).strong(),
                    ));
                    ui.add_space(7.0);

                    ui.horizontal(|ui| {
                        if let Some(channel) = &channel {
                            let (avatar_rect, _) =
                                ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::hover());
                            paint_avatar(ui, avatar_rect, channel);
                        }
                        ui.vertical(|ui| {
                            if let Some(channel) = &channel {
                                if ui
                                    .link(RichText::new(&channel.name).size(15.0).strong())
                                    .clicked()
                                {
                                    next_view = Some(View::Channel(channel.id.clone()));
                                }
                                ui.add(egui::Label::new(
                                    RichText::new(format!(
                                        "{} patrons",
                                        format_count(channel.patron_count)
                                    ))
                                    .size(12.0)
                                    .color(ui.visuals().weak_text_color()),
                                ));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !post.patreon_url.is_empty()
                                && ui.button("View on Patreon").clicked()
                            {
                                ui.ctx()
                                    .open_url(OpenUrl::new_tab(post.patreon_url.clone()));
                            }
                            if post.has_video()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Play video")
                                                .strong()
                                                .color(Color32::BLACK),
                                        )
                                        .fill(Color32::WHITE)
                                        .corner_radius(18.0)
                                        .min_size(Vec2::new(120.0, 36.0)),
                                    )
                                    .clicked()
                            {
                                play = true;
                            }
                        });
                    });

                    ui.add_space(12.0);
                    Frame::NONE
                        .fill(ui.visuals().widgets.inactive.bg_fill)
                        .corner_radius(12.0)
                        .inner_margin(Margin::symmetric(16, 13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(
                                    RichText::new(format!(
                                        "{} comments",
                                        format_count(post.comment_count)
                                    ))
                                    .size(12.0),
                                ));
                                ui.add(egui::Label::new(
                                    RichText::new(date_label(&post.published_at))
                                        .size(12.0)
                                        .color(ui.visuals().weak_text_color()),
                                ));
                                if !post.episode_label.is_empty() {
                                    chip(ui, &post.episode_label);
                                }
                                chip(ui, post.kind.label());
                            });
                            ui.add_space(6.0);
                            if post.description.is_empty() {
                                ui.add(egui::Label::new(
                                    RichText::new("No description for this post.")
                                        .color(ui.visuals().weak_text_color()),
                                ));
                            } else {
                                ui.add(
                                    egui::Label::new(RichText::new(&post.description).size(14.0))
                                        .wrap(),
                                );
                            }
                        });
                },
            );

            if !stacked {
                ui.add_space(18.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(364.0, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(364.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(
                                RichText::new("Up next").size(18.0).strong(),
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(channel) = &channel {
                                    ui.add(egui::Label::new(
                                        RichText::new(format!(
                                            "{} · {} videos",
                                            channel.name, channel.video_count
                                        ))
                                        .size(11.0)
                                        .color(ui.visuals().weak_text_color()),
                                    ));
                                }
                            });
                        });
                        ui.add_space(8.0);
                        for item in &up_next {
                            let item_channel = self.catalog.channel_for_post(item);
                            if side_card(ui, item, item_channel, 364.0) {
                                next_view = Some(View::Watch(item.id.clone()));
                            }
                            ui.add_space(7.0);
                        }
                    },
                );
            }
        });

        if stacked && !up_next.is_empty() {
            ui.add_space(18.0);
            ui.add(egui::Label::new(
                RichText::new("Up next").size(18.0).strong(),
            ));
            ui.add_space(8.0);
            for item in &up_next {
                let item_channel = self.catalog.channel_for_post(item);
                if side_card(ui, item, item_channel, width) {
                    next_view = Some(View::Watch(item.id.clone()));
                }
                ui.add_space(7.0);
            }
        }

        if play {
            self.play_post(post_id);
        }
        if let Some(view) = next_view {
            self.set_view(view);
        }
    }

    fn watch_media(&self, ui: &mut Ui, post: &Post) -> bool {
        let width = ui.available_width();
        let height = (width * 9.0 / 16.0).round();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        let painter = ui.painter();
        painter.rect_filled(rect, 14.0, Color32::BLACK);

        if post.kind == PostKind::Video {
            if let Some(poster) = &post.poster {
                paint_image(ui, rect, poster, 14.0);
            }
            painter.rect_filled(rect, 14.0, Color32::from_black_alpha(40));
            let center = rect.center();
            painter.circle_filled(
                center,
                38.0,
                Color32::from_rgba_unmultiplied(240, 240, 240, 235),
            );
            painter.add(Shape::convex_polygon(
                vec![
                    center + Vec2::new(-10.0, -15.0),
                    center + Vec2::new(18.0, 0.0),
                    center + Vec2::new(-10.0, 15.0),
                ],
                Color32::BLACK,
                Stroke::NONE,
            ));
            painter.text(
                Pos2::new(center.x, center.y + 56.0),
                Align2::CENTER_TOP,
                if response.hovered() {
                    "Play in mpv"
                } else {
                    "Play video"
                },
                FontId::proportional(13.0),
                Color32::from_white_alpha(230),
            );
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            response.clicked()
        } else if post.kind == PostKind::Image {
            if let Some(image) = &post.image {
                paint_image(ui, rect, image, 14.0);
            }
            false
        } else {
            Frame::NONE
                .fill(Color32::from_rgb(24, 24, 24))
                .corner_radius(14.0)
                .inner_margin(Margin::symmetric(30, 30))
                .show(ui, |ui| {
                    ui.set_min_height((height - 60.0).max(180.0));
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.add(egui::Label::new(
                            RichText::new("TEXT POST").size(10.0).strong().color(ACCENT),
                        ));
                        ui.add_space(5.0);
                        ui.add(egui::Label::new(
                            RichText::new(&post.title)
                                .size(28.0)
                                .strong()
                                .color(Color32::WHITE),
                        ));
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(first_paragraph(&post.description))
                                    .size(15.0)
                                    .color(Color32::from_white_alpha(205)),
                            )
                            .wrap(),
                        );
                    });
                });
            false
        }
    }

    fn footer(&self, ui: &mut Ui) {
        ui.add_space(32.0);
        ui.separator();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(
                RichText::new(format!(
                    "{} {} · {} posts",
                    self.catalog.channels.len(),
                    if self.catalog.channels.len() == 1 {
                        "channel"
                    } else {
                        "channels"
                    },
                    self.catalog.posts.len()
                ))
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(
                    RichText::new(format!("Local archive · {}", self.data_dir.display()))
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                ));
            });
        });
    }

    fn error_view(&mut self, ui: &mut Ui, message: &str) {
        Frame::NONE
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(14.0)
            .inner_margin(Margin::symmetric(26, 45))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add(egui::Label::new(
                        RichText::new("Could not load the archive")
                            .size(24.0)
                            .strong(),
                    ));
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(
                        RichText::new(message).color(ui.visuals().weak_text_color()),
                    ));
                    ui.add_space(16.0);
                    if ui.button("Retry").clicked() {
                        self.reload(false);
                    }
                });
            });
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((message, started)) = &self.notice else {
            return;
        };
        if started.elapsed() > Duration::from_secs(5) {
            self.notice = None;
            return;
        }
        let message = message.clone();
        egui::Area::new(egui::Id::unique("seshat-toast"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -22.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(Color32::from_rgb(28, 28, 28))
                    .corner_radius(10.0)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(22)))
                    .show(ui, |ui| {
                        ui.set_min_width(280.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(message).color(Color32::from_rgb(240, 240, 240)),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(300));
    }
}

impl eframe::App for SeshatApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let physical_width = ctx.viewport_rect().width() * ctx.pixels_per_point();
        if (physical_width - self.last_physical_width).abs() > 64.0 {
            self.last_physical_width = physical_width;
            let zoom: f32 = if physical_width >= 3000.0 {
                1.5
            } else if physical_width >= 2400.0 {
                1.2
            } else {
                1.0
            };
            if (ctx.zoom_factor() - zoom).abs() > 0.01 {
                ctx.set_zoom_factor(zoom);
            }
        }
        let theme = if self.dark { Theme::Dark } else { Theme::Light };
        let bg = ctx.style_of(theme).visuals.panel_fill;

        egui::Panel::top("seshat-header")
            .frame(Frame::NONE.fill(bg).inner_margin(Margin::symmetric(20, 9)))
            .show(ui, |ui| self.header(ui));

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(bg).inner_margin(Margin::symmetric(20, 14)))
            .show(ui, |ui| {
                let key = self.view_key();
                ScrollArea::vertical()
                    .id_salt(key)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let available = ui.available_width();
                        let max_width = 1660.0;
                        let pad = ((available - max_width) / 2.0).max(0.0);
                        ui.horizontal_top(|ui| {
                            ui.add_space(pad);
                            ui.vertical(|ui| {
                                ui.set_width(available.min(max_width));
                                if let Some(error) = self.error.clone() {
                                    if self.catalog.channels.is_empty() {
                                        self.error_view(ui, &error);
                                        return;
                                    }
                                }
                                match self.view.clone() {
                                    View::Home => self.home(ui),
                                    View::Channels => self.channels_view(ui),
                                    View::Channel(id) => self.channel_view(ui, &id),
                                    View::Watch(id) => self.watch_view(ui, &id),
                                }
                            });
                        });
                    });
            });

        self.toast(&ctx);
    }
}

/* --------------------------------------------------------------------------
Painting helpers
-------------------------------------------------------------------------- */

fn paint_logo(painter: &egui::Painter, rect: Rect, color: Color32) {
    let scale = rect.width().min(rect.height()) / 64.0;
    let center = rect.center();
    let point =
        |x: f32, y: f32| Pos2::new(center.x + (x - 32.0) * scale, center.y + (y - 32.0) * scale);

    let stroke = egui::epaint::PathStroke::new(7.0 * scale, color);
    let curves = [
        [
            point(45.0, 18.0),
            point(35.0, 12.0),
            point(22.0, 15.0),
            point(20.0, 24.0),
        ],
        [
            point(20.0, 24.0),
            point(18.0, 33.0),
            point(30.0, 32.0),
            point(38.0, 35.0),
        ],
        [
            point(38.0, 35.0),
            point(46.0, 38.0),
            point(47.0, 48.0),
            point(39.0, 51.0),
        ],
        [
            point(39.0, 51.0),
            point(31.0, 54.0),
            point(22.0, 52.0),
            point(18.0, 47.0),
        ],
    ];
    for points in curves {
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            stroke.clone(),
        ));
    }
    for joint in [
        point(20.0, 24.0),
        point(38.0, 35.0),
        point(39.0, 51.0),
        point(45.0, 18.0),
        point(18.0, 47.0),
    ] {
        painter.circle_filled(joint, 3.5 * scale, color);
    }
}

fn nav_tab(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    avatar: Option<&ImageSource>,
) -> egui::Response {
    let avatar_space = if avatar.is_some() { 25.0 } else { 0.0 };
    let width = (label.chars().count() as f32 * 7.2 + avatar_space + 26.0).max(54.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    let hovered = response.hovered();
    let dark = ui.visuals().dark_mode;
    let background = if selected {
        if dark {
            Color32::from_rgb(58, 58, 58)
        } else {
            Color32::from_rgb(218, 218, 218)
        }
    } else if hovered {
        if dark {
            Color32::from_rgb(38, 38, 38)
        } else {
            Color32::from_rgb(236, 236, 236)
        }
    } else {
        Color32::TRANSPARENT
    };
    if background != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 15.0, background);
    }

    let text_color = if selected || hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let mut x = rect.left() + 13.0;
    if let Some(source) = avatar {
        let avatar_rect =
            Rect::from_center_size(Pos2::new(x + 9.0, rect.center().y), Vec2::new(18.0, 18.0));
        ui.painter().circle_filled(
            avatar_rect.center(),
            9.0,
            ui.visuals().widgets.inactive.bg_fill,
        );
        egui::Image::new(source.uri())
            .fit_to_exact_size(Vec2::new(18.0, 18.0))
            .corner_radius(9.0)
            .paint_at(ui, avatar_rect);
        x += 25.0;
    }
    ui.painter().text(
        Pos2::new(x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        text_color,
    );

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn paint_image(ui: &Ui, rect: Rect, source: &ImageSource, radius: f32) {
    egui::Image::new(source.uri())
        .fit_to_exact_size(rect.size())
        .corner_radius(radius)
        .paint_at(ui, rect);
}

fn paint_avatar(ui: &Ui, rect: Rect, channel: &Channel) {
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        rect.width() / 2.0,
        Color32::from_rgb(55, 55, 55),
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        channel
            .name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
        FontId::proportional(rect.width() * 0.4),
        Color32::WHITE,
    );
    if let Some(avatar) = &channel.avatar {
        paint_image(ui, rect, avatar, rect.width() / 2.0);
    }
}

fn paint_pill(painter: &egui::Painter, min: Pos2, text: &str) -> f32 {
    let width = text.chars().count() as f32 * 6.7 + 20.0;
    let rect = Rect::from_min_size(min, Vec2::new(width, 26.0));
    painter.rect_filled(rect, 13.0, Color32::from_white_alpha(26));
    painter.rect_stroke(
        rect,
        13.0,
        Stroke::new(1.0, Color32::from_white_alpha(18)),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.0),
        Color32::from_white_alpha(226),
    );
    width
}

fn chip(ui: &mut Ui, text: &str) {
    Frame::NONE
        .fill(ui.visuals().widgets.inactive.bg_fill)
        .corner_radius(999.0)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.add(egui::Label::new(
                RichText::new(text)
                    .size(10.5)
                    .strong()
                    .color(ui.visuals().weak_text_color()),
            ));
        });
}

fn format_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}K", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

fn date_label(iso: &str) -> String {
    if iso.len() >= 10 {
        iso[..10].to_owned()
    } else {
        iso.to_owned()
    }
}

fn first_paragraph(text: &str) -> String {
    text.split("\n\n")
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn fallback_color(id: &str) -> Color32 {
    let mut hash: u32 = 0;
    for byte in id.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    match hash % 4 {
        0 => Color32::from_rgb(32, 32, 32),
        1 => Color32::from_rgb(24, 24, 24),
        2 => Color32::from_rgb(38, 38, 38),
        _ => Color32::from_rgb(20, 20, 20),
    }
}

fn paint_badge(painter: &egui::Painter, rect: Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let width = text.chars().count() as f32 * 6.6 + 14.0;
    let height = 20.0;
    let badge = Rect::from_min_size(
        Pos2::new(rect.right() - width - 8.0, rect.bottom() - height - 8.0),
        Vec2::new(width, height),
    );
    painter.rect_filled(badge, 5.0, Color32::from_black_alpha(220));
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.0),
        Color32::WHITE,
    );
}

fn paint_episode(painter: &egui::Painter, rect: Rect, text: &str) {
    if text.is_empty() {
        return;
    }
    let width = text.chars().count() as f32 * 7.0 + 14.0;
    let badge = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
        Vec2::new(width, 21.0),
    );
    painter.rect_filled(badge, 5.0, Color32::from_black_alpha(205));
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(10.5),
        Color32::WHITE,
    );
}

fn paint_thumb(ui: &Ui, rect: Rect, post: &Post) {
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, fallback_color(&post.id));
    if let Some(source) = &post.thumb {
        paint_image(ui, rect, source, 12.0);
    }
    paint_episode(ui.painter(), rect, &post.episode_label);
    paint_badge(ui.painter(), rect, &post.badge());
}

fn paint_mini_thumb(ui: &Ui, rect: Rect, post: &Post) {
    ui.painter()
        .rect_filled(rect, 8.0, fallback_color(&post.id));
    if let Some(source) = &post.thumb {
        paint_image(ui, rect, source, 8.0);
    }
}

/* --------------------------------------------------------------------------
Cards
-------------------------------------------------------------------------- */

fn post_card(ui: &mut Ui, post: &Post, channel: Option<&Channel>, width: f32) -> bool {
    let image_height = (width * 9.0 / 16.0).round();
    let height = image_height + 82.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min))
            .id_salt(("post-card", post.id.as_str())),
    );
    child.set_width(width);
    child.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
    child
        .painter()
        .rect_filled(rect, 14.0, child.visuals().faint_bg_color);

    let (thumb_rect, _) = child.allocate_exact_size(Vec2::new(width, image_height), Sense::hover());
    paint_thumb(&child, thumb_rect, post);

    child.allocate_ui_with_layout(
        Vec2::new(width, 82.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(14.0);
            if let Some(channel) = channel {
                let (avatar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(28.0, 28.0), Sense::hover());
                paint_avatar(ui, avatar_rect, channel);
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.set_max_width(width - 70.0);
                ui.add(egui::Label::new(
                    RichText::new(&post.title).size(14.0).strong(),
                ).wrap());
                if let Some(channel) = channel {
                    ui.add(egui::Label::new(
                        RichText::new(&channel.name)
                            .size(11.5)
                            .color(ui.visuals().weak_text_color()),
                    ));
                }
                ui.add(egui::Label::new(
                    RichText::new(format!(
                        "{} comments · {}",
                        format_count(post.comment_count),
                        date_label(&post.published_at)
                    ))
                    .size(10.5)
                    .color(ui.visuals().weak_text_color()),
                ));
            });
        },
    );

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            rect,
            14.0,
            Stroke::new(1.2, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn channel_card(ui: &mut Ui, channel: &Channel, latest: &[Post], width: f32) -> bool {
    let height = 330.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 15.0, ui.visuals().faint_bg_color);
    painter.rect_stroke(
        rect,
        15.0,
        Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        StrokeKind::Inside,
    );

    let banner = Rect::from_min_size(rect.min, Vec2::new(width, 104.0));
    painter.rect_filled(banner, 15.0, fallback_color(&channel.id));
    let banner_painter = ui.painter_at(banner);
    if let Some(source) = &channel.banner {
        paint_image(ui, banner, source, 15.0);
        banner_painter.rect_filled(banner, 15.0, Color32::from_black_alpha(70));
    } else {
        banner_painter.circle_filled(
            Pos2::new(banner.right() - 60.0, banner.top() + 10.0),
            100.0,
            Color32::from_white_alpha(18),
        );
    }

    let avatar_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 54.0, banner.bottom() - 2.0),
        Vec2::new(66.0, 66.0),
    );
    paint_avatar(ui, avatar_rect, channel);

    let text_x = rect.left() + 98.0;
    ui.painter().text(
        Pos2::new(text_x, banner.bottom() + 14.0),
        Align2::LEFT_TOP,
        &channel.name,
        FontId::proportional(20.0),
        ui.visuals().text_color(),
    );
    ui.painter().text(
        Pos2::new(text_x, banner.bottom() + 40.0),
        Align2::LEFT_TOP,
        &channel.handle,
        FontId::proportional(11.5),
        ui.visuals().weak_text_color(),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 18.0, banner.bottom() + 76.0),
        Align2::LEFT_TOP,
        format!(
            "{} videos · {} posts · {} patrons",
            channel.video_count,
            channel.post_count,
            format_count(channel.patron_count)
        ),
        FontId::proportional(12.0),
        ui.visuals().weak_text_color(),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 18.0, banner.bottom() + 97.0),
        Align2::LEFT_TOP,
        &channel.tagline,
        FontId::proportional(12.5),
        ui.visuals().weak_text_color(),
    );

    if !latest.is_empty() {
        let thumb_width = (width - 36.0 - 15.0) / 4.0;
        let thumb_height = thumb_width * 9.0 / 16.0;
        let top = rect.bottom() - thumb_height - 42.0;
        for (index, post) in latest.iter().take(4).enumerate() {
            let thumb = Rect::from_min_size(
                Pos2::new(rect.left() + 18.0 + index as f32 * (thumb_width + 5.0), top),
                Vec2::new(thumb_width, thumb_height),
            );
            paint_mini_thumb(ui, thumb, post);
        }
    }

    ui.painter().text(
        Pos2::new(rect.left() + 18.0, rect.bottom() - 20.0),
        Align2::LEFT_TOP,
        "Open channel",
        FontId::proportional(11.5),
        ui.visuals().weak_text_color(),
    );
    ui.painter().text(
        Pos2::new(rect.right() - 24.0, rect.bottom() - 23.0),
        Align2::RIGHT_TOP,
        ">",
        FontId::proportional(16.0),
        ui.visuals().weak_text_color(),
    );

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            rect,
            15.0,
            Stroke::new(1.2, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn side_card(ui: &mut Ui, post: &Post, channel: Option<&Channel>, width: f32) -> bool {
    let height = 82.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 10.0, ui.visuals().faint_bg_color);

    let thumb_rect = Rect::from_min_size(rect.min + Vec2::new(5.0, 5.0), Vec2::new(136.0, 72.0));
    paint_thumb(ui, thumb_rect, post);

    let text_x = thumb_rect.right() + 10.0;
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 10.0),
        Align2::LEFT_TOP,
        truncate(&post.title, 42),
        FontId::proportional(13.0),
        ui.visuals().text_color(),
    );
    if let Some(channel) = channel {
        ui.painter().text(
            Pos2::new(text_x, rect.top() + 33.0),
            Align2::LEFT_TOP,
            &channel.name,
            FontId::proportional(11.0),
            ui.visuals().weak_text_color(),
        );
    }
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 51.0),
        Align2::LEFT_TOP,
        format!(
            "{} comments · {}",
            format_count(post.comment_count),
            date_label(&post.published_at)
        ),
        FontId::proportional(10.5),
        ui.visuals().weak_text_color(),
    );

    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            rect,
            10.0,
            Stroke::new(1.0, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut result = text
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect::<String>();
        result.push('…');
        result
    }
}
