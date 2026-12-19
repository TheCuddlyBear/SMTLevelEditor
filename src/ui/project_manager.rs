use crate::level::{MAX_DIFFICULTY, MIN_DIFFICULTY};
use crate::projects::{
    ProjectEntry, create_project, default_levels_dir, delete_project, detect_smtgame_levels_dir,
    duplicate_project, reveal_in_explorer, scan_projects, slugify_id,
};
use crate::settings::{SettingsEvent, SettingsStore};
use crate::theme;
use crate::ui::text_input::{InputMode, TextInput, TextInputEvent};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum ProjectManagerEvent {
    OpenLevel(PathBuf),
}

pub struct ProjectManagerView {
    active_root: PathBuf,
    smtgame_dir: Option<PathBuf>,
    projects: Vec<ProjectEntry>,
    search_input: Entity<TextInput>,
    show_create: bool,
    new_title: Entity<TextInput>,
    new_artist: Entity<TextInput>,
    new_id: Entity<TextInput>,
    new_bpm: Entity<TextInput>,
    new_difficulty: Option<i32>,
    id_edited_manually: bool,
    syncing_id: bool,
    picked_audio: Option<PathBuf>,
    confirm_delete_folder: Option<PathBuf>,
    banner_message: Option<(String, bool)>,
}

impl EventEmitter<ProjectManagerEvent> for ProjectManagerView {}

impl ProjectManagerView {
    pub fn new(settings_store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        let configured_dir = settings_store
            .read(cx)
            .settings
            .default_levels_dir
            .clone()
            .filter(|d| d.is_dir());
        let active_root = configured_dir.unwrap_or_else(default_levels_dir);
        let smtgame_dir = detect_smtgame_levels_dir();
        let projects = scan_projects(&active_root);

        cx.subscribe(&settings_store, |this, _, event, cx| {
            if let SettingsEvent::LevelsDirChanged(maybe_dir) = event {
                let target = maybe_dir
                    .clone()
                    .filter(|d| d.is_dir())
                    .unwrap_or_else(default_levels_dir);
                this.switch_root(target, cx);
            }
        })
        .detach();

        let search_input = cx.new(|cx| TextInput::new(cx, "Search levels by title, artist, or id...", "", InputMode::Text));
        let new_title = cx.new(|cx| TextInput::new(cx, "My New Song", "", InputMode::Text));
        let new_artist = cx.new(|cx| TextInput::new(cx, "Artist Name", "", InputMode::Text));
        let new_id = cx.new(|cx| TextInput::new(cx, "my-new-song", "", InputMode::Text));
        let new_bpm = cx.new(|cx| TextInput::new(cx, "120", "120", InputMode::UnsignedInt));

        cx.subscribe(&search_input, |_, _, _, cx| cx.notify()).detach();
        cx.subscribe(&new_title, |this, _, event, cx| {
            if let TextInputEvent::Changed(val) = event
                && !this.id_edited_manually
            {
                let slug = if val.trim().is_empty() {
                    String::new()
                } else {
                    slugify_id(val)
                };
                this.syncing_id = true;
                this.new_id.update(cx, |i, cx| i.set_value(slug, cx));
                this.syncing_id = false;
            }
        })
        .detach();
        cx.subscribe(&new_id, |this, _, event, cx| {
            if !this.syncing_id
                && matches!(event, TextInputEvent::Changed(_))
            {
                this.id_edited_manually = !this.new_id.read(cx).value().trim().is_empty();
            }
        })
        .detach();

        Self {
            active_root,
            smtgame_dir,
            projects,
            search_input,
            show_create: false,
            new_title,
            new_artist,
            new_id,
            new_bpm,
            new_difficulty: None,
            id_edited_manually: false,
            syncing_id: false,
            picked_audio: None,
            confirm_delete_folder: None,
            banner_message: None,
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let _ = default_levels_dir();
        self.smtgame_dir = detect_smtgame_levels_dir();
        self.projects = scan_projects(&self.active_root);
        self.confirm_delete_folder = None;
        cx.notify();
    }

    pub fn set_error(&mut self, msg: String, cx: &mut Context<Self>) {
        self.banner_message = Some((msg, true));
        cx.notify();
    }

    fn switch_root(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.active_root = dir;
        self.banner_message = None;
        self.refresh(cx);
    }

    fn browse_folder(&mut self, cx: &mut Context<Self>) {
        let current = self.active_root.clone();
        let task = cx.background_executor().spawn(async move {
            rfd::FileDialog::new()
                .set_title("Select Levels Folder")
                .set_directory(&current)
                .pick_folder()
        });
        cx.spawn(async move |this, cx| {
            if let Some(folder) = task.await {
                let _ = this.update(cx, |this, cx| this.switch_root(folder, cx));
            }
        })
        .detach();
    }

    fn open_external_level(&mut self, cx: &mut Context<Self>) {
        let current = self.active_root.clone();
        let task = cx.background_executor().spawn(async move {
            rfd::FileDialog::new()
                .set_title("Open Level JSON")
                .add_filter("Level JSON", &["json"])
                .set_directory(&current)
                .pick_file()
        });
        cx.spawn(async move |this, cx| {
            if let Some(path) = task.await {
                let _ = this.update(cx, |_, cx| {
                    cx.emit(ProjectManagerEvent::OpenLevel(path));
                });
            }
        })
        .detach();
    }

    fn pick_new_audio(&mut self, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move {
            rfd::FileDialog::new()
                .set_title("Select Song Audio (.ogg recommended for SMTGame)")
                .add_filter("Audio Files", &["ogg", "wav", "mp3", "flac", "m4a"])
                .pick_file()
        });
        cx.spawn(async move |this, cx| {
            if let Some(path) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.picked_audio = Some(path);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn create_and_open(&mut self, cx: &mut Context<Self>) {
        let title = self.new_title.read(cx).value().trim().to_string();
        let artist = self.new_artist.read(cx).value().trim().to_string();
        let id = self.new_id.read(cx).value().trim().to_string();
        let bpm = self
            .new_bpm
            .read(cx)
            .value()
            .parse::<i32>()
            .unwrap_or(120)
            .clamp(20, 400);

        match create_project(
            &self.active_root,
            &title,
            &artist,
            &id,
            bpm,
            self.new_difficulty,
            self.picked_audio.as_deref(),
        ) {
            Ok(level_path) => {
                self.show_create = false;
                self.picked_audio = None;
                self.new_difficulty = None;
                self.id_edited_manually = false;
                self.new_title.update(cx, |i, cx| i.set_value("", cx));
                self.new_artist.update(cx, |i, cx| i.set_value("", cx));
                self.new_id.update(cx, |i, cx| i.set_value("", cx));
                self.new_bpm.update(cx, |i, cx| i.set_value("120", cx));
                self.refresh(cx);
                cx.emit(ProjectManagerEvent::OpenLevel(level_path));
            }
            Err(err) => {
                self.banner_message = Some((format!("Failed to create level: {err}"), true));
                cx.notify();
            }
        }
    }
}

impl Render for ProjectManagerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search_input.read(cx).value().trim().to_ascii_lowercase();
        let filtered: Vec<ProjectEntry> = self
            .projects
            .iter()
            .filter(|p| {
                if query.is_empty() {
                    return true;
                }
                let title = p.display_title().to_ascii_lowercase();
                let artist = p.display_artist().to_ascii_lowercase();
                let folder = p.folder_name.to_ascii_lowercase();
                let id = p
                    .definition
                    .as_ref()
                    .map(|d| d.id.to_ascii_lowercase())
                    .unwrap_or_default();
                title.contains(&query)
                    || artist.contains(&query)
                    || folder.contains(&query)
                    || id.contains(&query)
            })
            .cloned()
            .collect();

        let root_str = self.active_root.display().to_string();
        let smtgame_dir = self.smtgame_dir.clone();
        let user_dir = default_levels_dir();
        let is_user_dir = self.active_root == user_dir;

        div()
            .size_full()
            .bg(theme::c(theme::BG_APP))
            .flex()
            .flex_col()
            .p(px(24.0))
            .gap(px(16.0))
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::c(theme::TEXT_PRIMARY))
                                    .child("Projects"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child(format!("Library folder: {root_str}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .when(!is_user_dir, |d| {
                                d.child(pm_btn("pm-user-dir", "TouchMusic/levels").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.switch_root(default_levels_dir(), cx);
                                    }),
                                ))
                            })
                            .when_some(smtgame_dir, |d, game_dir| {
                                if self.active_root == game_dir {
                                    d
                                } else {
                                    d.child(pm_btn("pm-game-dir", "SMTGame/levels").on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.switch_root(game_dir.clone(), cx);
                                        }),
                                    ))
                                }
                            })
                            .child(pm_btn("pm-browse", "Switch Folder...").on_click(
                                cx.listener(|this, _, _, cx| this.browse_folder(cx)),
                            ))
                            .child(pm_btn("pm-open-file", "Open File...").on_click(
                                cx.listener(|this, _, _, cx| this.open_external_level(cx)),
                            ))
                            .child(pm_btn("pm-refresh", "Refresh").on_click(
                                cx.listener(|this, _, _, cx| this.refresh(cx)),
                            ))
                            .child(
                                div()
                                    .id("pm-new-toggle")
                                    .h(px(32.0))
                                    .px(px(12.0))
                                    .rounded(px(6.0))
                                    .bg(theme::c(theme::ACCENT_PRIMARY))
                                    .hover(|s| s.bg(theme::c(theme::ACCENT_PRIMARY_HOVER)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_create = !this.show_create;
                                        cx.notify();
                                    }))
                                    .child(if self.show_create {
                                        "Close Form"
                                    } else {
                                        "+ New Level"
                                    }),
                            ),
                    ),
            )
            // Optional status banner
            .when_some(self.banner_message.clone(), |d, (msg, is_err)| {
                d.child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(if is_err {
                            theme::ca(0xef444422)
                        } else {
                            theme::ca(0x22c55e22)
                        })
                        .border_1()
                        .border_color(if is_err {
                            theme::c(theme::DANGER)
                        } else {
                            theme::c(theme::SUCCESS)
                        })
                        .text_xs()
                        .text_color(if is_err {
                            theme::c(theme::DANGER)
                        } else {
                            theme::c(theme::SUCCESS)
                        })
                        .child(msg),
                )
            })
            // Inline New Level Form
            .when(self.show_create, |d| {
                let audio_label = self
                    .picked_audio
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map(|s| format!("Audio: {s}"))
                    .unwrap_or_else(|| "Choose Audio File (.ogg / .wav / .mp3)...".to_string());

                d.child(
                    div()
                        .p(px(16.0))
                        .rounded(px(8.0))
                        .bg(theme::c(theme::BG_PANEL))
                        .border_1()
                        .border_color(theme::c(theme::BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::c(theme::TEXT_PRIMARY))
                                .child("Create New Level"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::TEXT_MUTED))
                                                .child("Title"),
                                        )
                                        .child(self.new_title.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::TEXT_MUTED))
                                                .child("Artist"),
                                        )
                                        .child(self.new_artist.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::TEXT_MUTED))
                                                .child("Folder / Level ID"),
                                        )
                                        .child(self.new_id.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(100.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::TEXT_MUTED))
                                                .child("BPM"),
                                        )
                                        .child(self.new_bpm.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::c(theme::TEXT_MUTED))
                                        .child("Difficulty (1–8, optional)"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("pm-diff-none")
                                                .w(px(28.0))
                                                .h(px(26.0))
                                                .rounded(px(5.0))
                                                .bg(if self.new_difficulty.is_none() {
                                                    theme::c(theme::ACCENT_PRIMARY)
                                                } else {
                                                    theme::c(theme::BG_ELEVATED)
                                                })
                                                .border_1()
                                                .border_color(if self.new_difficulty.is_none() {
                                                    theme::c(theme::ACCENT_PRIMARY)
                                                } else {
                                                    theme::c(theme::BORDER)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .text_color(if self.new_difficulty.is_none() {
                                                    rgb(0xffffff)
                                                } else {
                                                    theme::c(theme::TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.new_difficulty = None;
                                                    cx.notify();
                                                }))
                                                .child("—"),
                                        )
                                        .children((MIN_DIFFICULTY..=MAX_DIFFICULTY).map(|n| {
                                            let active = self.new_difficulty == Some(n);
                                            div()
                                                .id(("pm-diff-val", n as usize))
                                                .w(px(28.0))
                                                .h(px(26.0))
                                                .rounded(px(5.0))
                                                .bg(if active {
                                                    theme::c(theme::ACCENT_PRIMARY)
                                                } else {
                                                    theme::c(theme::BG_ELEVATED)
                                                })
                                                .border_1()
                                                .border_color(if active {
                                                    theme::c(theme::ACCENT_PRIMARY)
                                                } else {
                                                    theme::c(theme::BORDER)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .text_color(if active {
                                                    rgb(0xffffff)
                                                } else {
                                                    theme::c(theme::TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.new_difficulty = Some(n);
                                                    cx.notify();
                                                }))
                                                .child(n.to_string())
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    pm_btn("pm-pick-audio", audio_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pick_new_audio(cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("pm-create-submit")
                                        .h(px(32.0))
                                        .px(px(16.0))
                                        .rounded(px(6.0))
                                        .bg(theme::c(theme::SUCCESS))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0x0b1116))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.create_and_open(cx);
                                        }))
                                        .child("Create & Open in Editor"),
                                ),
                        ),
                )
            })
            // Search Bar
            .child(
                div()
                    .w(px(420.0))
                    .child(self.search_input.clone()),
            )
            // Project List
            .child(
                div()
                    .id("pm-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when(filtered.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(28.0))
                                .rounded(px(8.0))
                                .bg(theme::c(theme::BG_PANEL))
                                .border_1()
                                .border_color(theme::c(theme::BORDER_SUBTLE))
                                .text_sm()
                                .text_color(theme::c(theme::TEXT_MUTED))
                                .child("No levels found in this folder. Click '+ New Level' to create one, or switch folders above."),
                        )
                    })
                    .children(filtered.into_iter().enumerate().map(|(idx, entry)| {
                        self.render_project_card(idx, entry, cx)
                    })),
            )
    }
}

impl ProjectManagerView {
    fn render_project_card(
        &self,
        idx: usize,
        entry: ProjectEntry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let level_path = entry.level_json_path.clone();
        let folder_path = entry.folder_path.clone();
        let is_confirming_del = self.confirm_delete_folder.as_ref() == Some(&folder_path);

        let err_count = entry.error_count();
        let warn_count = entry.warning_count();
        let (badge_text, badge_bg, badge_fg) = if let Some(err) = &entry.load_error {
            (
                format!("Parse error: {err}"),
                theme::ca(0xef444422),
                theme::c(theme::DANGER),
            )
        } else if err_count > 0 {
            (
                format!("{err_count} error(s)"),
                theme::ca(0xef444422),
                theme::c(theme::DANGER),
            )
        } else if warn_count > 0 {
            (
                format!("{warn_count} warning(s)"),
                theme::ca(0xf59e0b22),
                theme::c(theme::WARNING),
            )
        } else {
            (
                "Valid".to_string(),
                theme::ca(0x22c55e22),
                theme::c(theme::SUCCESS),
            )
        };

        let meta_summary = if let Some(def) = &entry.definition {
            let lyric_count = def.notes.iter().filter(|n| n.lyric.is_some()).count();
            if lyric_count > 0 {
                format!(
                    "id: {} · {} BPM · {} notes · {} lyrics · audio: {}",
                    def.id,
                    def.bpm,
                    def.notes.len(),
                    lyric_count,
                    def.audio_file
                )
            } else {
                format!(
                    "id: {} · {} BPM · {} notes · audio: {}",
                    def.id,
                    def.bpm,
                    def.notes.len(),
                    def.audio_file
                )
            }
        } else {
            format!("folder: {}", entry.folder_name)
        };
        let version_badge = entry.definition.as_ref().map(|d| d.format_version);
        let difficulty_badge = entry.definition.as_ref().and_then(|d| d.difficulty);

        let title = entry.display_title().to_string();
        let artist = entry.display_artist().to_string();
        let entry_for_dup = entry.clone();
        let folder_for_open = folder_path.clone();
        let folder_for_del = folder_path.clone();

        div()
            .id(("pm-card", idx))
            .p(px(14.0))
            .rounded(px(8.0))
            .bg(theme::c(theme::BG_PANEL))
            .hover(|s| s.bg(theme::c(theme::BG_ELEVATED)))
            .border_1()
            .border_color(theme::c(theme::BORDER_SUBTLE))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::c(theme::TEXT_PRIMARY))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_SECONDARY))
                                    .child(format!("by {artist}")),
                            )
                            .when_some(version_badge, |d, ver| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(theme::ca(if ver >= 2 { 0x4f8cff22 } else { 0x64748b22 }))
                                        .text_xs()
                                        .text_color(if ver >= 2 {
                                            theme::c(theme::ACCENT_PRIMARY)
                                        } else {
                                            theme::c(theme::TEXT_MUTED)
                                        })
                                        .child(format!("v{ver}")),
                                )
                            })
                            .when_some(difficulty_badge, |d, diff| {
                                d.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(theme::ca(0xf59e0b22))
                                        .text_xs()
                                        .text_color(theme::c(theme::WARNING))
                                        .child(format!("Diff {diff}/{MAX_DIFFICULTY}")),
                                )
                            })
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(badge_bg)
                                    .text_xs()
                                    .text_color(badge_fg)
                                    .child(badge_text),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_MUTED))
                            .child(meta_summary),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id(("pm-open", idx))
                            .h(px(30.0))
                            .px(px(12.0))
                            .rounded(px(5.0))
                            .bg(theme::c(theme::ACCENT_PRIMARY))
                            .hover(|s| s.bg(theme::c(theme::ACCENT_PRIMARY_HOVER)))
                            .flex()
                            .items_center()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ProjectManagerEvent::OpenLevel(level_path.clone()));
                            }))
                            .child("Open"),
                    )
                    .child(pm_btn(("pm-dup", idx), "Duplicate").on_click(cx.listener(
                        move |this, _, _, cx| {
                            match duplicate_project(&entry_for_dup, &this.active_root) {
                                Ok(_) => {
                                    this.banner_message =
                                        Some(("Duplicated level".to_string(), false));
                                    this.refresh(cx);
                                }
                                Err(err) => {
                                    this.banner_message =
                                        Some((format!("Duplicate failed: {err}"), true));
                                    cx.notify();
                                }
                            }
                        },
                    )))
                    .child(pm_btn(("pm-reveal", idx), "Folder").on_click(cx.listener(
                        move |_, _, _, _| {
                            reveal_in_explorer(&folder_for_open);
                        },
                    )))
                    .child(
                        div()
                            .id(("pm-del", idx))
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(5.0))
                            .bg(if is_confirming_del {
                                theme::c(theme::DANGER)
                            } else {
                                theme::c(theme::BG_ELEVATED)
                            })
                            .border_1()
                            .border_color(if is_confirming_del {
                                theme::c(theme::DANGER)
                            } else {
                                theme::c(theme::BORDER)
                            })
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(if is_confirming_del {
                                rgb(0xffffff)
                            } else {
                                theme::c(theme::DANGER)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.confirm_delete_folder.as_ref() == Some(&folder_for_del) {
                                    match delete_project(&folder_for_del) {
                                        Ok(()) => {
                                            this.banner_message =
                                                Some(("Deleted level folder".to_string(), false));
                                            this.refresh(cx);
                                        }
                                        Err(err) => {
                                            this.banner_message =
                                                Some((format!("Delete failed: {err}"), true));
                                            this.confirm_delete_folder = None;
                                            cx.notify();
                                        }
                                    }
                                } else {
                                    this.confirm_delete_folder = Some(folder_for_del.clone());
                                    cx.notify();
                                }
                            }))
                            .child(if is_confirming_del {
                                "Confirm Delete?"
                            } else {
                                "Delete"
                            }),
                    ),
            )
    }
}

fn pm_btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .bg(theme::c(theme::BG_ELEVATED))
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .border_1()
        .border_color(theme::c(theme::BORDER))
        .flex()
        .items_center()
        .text_xs()
        .text_color(theme::c(theme::TEXT_PRIMARY))
        .cursor_pointer()
        .child(label.into())
}
