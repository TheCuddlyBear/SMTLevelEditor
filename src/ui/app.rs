use crate::audio::{AudioEngine, decode_audio_file_with_progress};
use crate::level::{SnapDivision, format_timecode, load_level, ms_to_bar_beat};
use crate::midi::{ParsedMidi, parse_midi_file};
use crate::settings::SettingsStore;
use crate::theme;
use crate::ui::about_window::AboutWindow;
use crate::ui::inspector::{InspectorEvent, InspectorView};
use crate::ui::midi_import_window::MidiImportWindow;
use crate::ui::piano_roll::PianoRollView;
use crate::ui::project_manager::{ProjectManagerEvent, ProjectManagerView};
use crate::ui::settings_window::SettingsWindow;
use crate::ui::store::{EditorStore, EditorTool};
use crate::ui::titlebar::render_titlebar;
use crate::updater::{UpdateState, UpdateStore};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppScreen {
    ProjectManager,
    Loading,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MixerChannel {
    Song,
    Notes,
    Metronome,
}

struct LoadingState {
    generation: u64,
    level_label: Arc<Mutex<String>>,
    stage: Arc<Mutex<String>>,
    progress_permille: Arc<AtomicU32>,
    cancel_flag: Arc<AtomicBool>,
    started_at: Instant,
}

pub struct AppView {
    focus_handle: FocusHandle,
    screen: AppScreen,
    load_generation: u64,
    loading: Option<LoadingState>,
    confirm_leave_dirty: bool,
    store: Entity<EditorStore>,
    settings_store: Entity<SettingsStore>,
    update_store: Entity<UpdateStore>,
    project_manager: Entity<ProjectManagerView>,
    piano_roll: Entity<PianoRollView>,
    inspector: Entity<InspectorView>,
    settings_window: Option<WindowHandle<SettingsWindow>>,
    about_window: Option<WindowHandle<AboutWindow>>,
    midi_import_window: Option<WindowHandle<MidiImportWindow>>,
    dragging_mixer: Option<MixerChannel>,
    song_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    notes_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    metro_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Focusable for AppView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let audio = Arc::new(AudioEngine::new());
        let settings_store = cx.new(|_| SettingsStore::new(Arc::clone(&audio)));
        let update_store = cx.new(|_| UpdateStore::new());
        let initial_settings = settings_store.read(cx).settings.clone();
        let store = cx.new(|_| EditorStore::new(audio, &initial_settings));
        let project_manager = cx.new(|cx| ProjectManagerView::new(settings_store.clone(), cx));
        let piano_roll = cx.new(|cx| PianoRollView::new(store.clone(), cx));
        let inspector = cx.new(|cx| InspectorView::new(store.clone(), cx));

        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.observe(&settings_store, |_, _, cx| cx.notify()).detach();
        cx.observe(&update_store, |_, _, cx| cx.notify()).detach();

        cx.subscribe(&project_manager, |this, _, event, cx| match event {
            ProjectManagerEvent::OpenLevel(path) => {
                this.start_loading_level(path.clone(), cx);
            }
        })
        .detach();

        cx.subscribe(&inspector, |this, _, event, cx| match event {
            InspectorEvent::ImportMidi => {
                this.pick_and_open_midi_import(cx);
            }
        })
        .detach();

        if initial_settings.check_updates_on_startup {
            let prerelease = initial_settings.include_prereleases;
            update_store.update(cx, |u, cx| {
                u.check_for_updates(prerelease, true, cx);
            });
        }

        let app_weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            let _ = app_weak.update(cx, |this, cx| {
                if let Some(handle) = this.settings_window.take() {
                    let _ = handle.update(cx, |_, win, _| win.remove_window());
                }
                if let Some(handle) = this.about_window.take() {
                    let _ = handle.update(cx, |_, win, _| win.remove_window());
                }
                if let Some(handle) = this.midi_import_window.take() {
                    let _ = handle.update(cx, |_, win, _| win.remove_window());
                }
            });
            true
        });

        Self {
            focus_handle: cx.focus_handle(),
            screen: AppScreen::ProjectManager,
            load_generation: 0,
            loading: None,
            confirm_leave_dirty: false,
            store,
            settings_store,
            update_store,
            project_manager,
            piano_roll,
            inspector,
            settings_window: None,
            about_window: None,
            midi_import_window: None,
            dragging_mixer: None,
            song_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            notes_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            metro_slider_bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.settings_window {
            if handle.update(cx, |_, win, _| win.activate_window()).is_ok() {
                return;
            }
            self.settings_window = None;
        }
        let settings_store = self.settings_store.clone();
        let editor_store = self.store.clone();
        let update_store = self.update_store.clone();
        let bounds = Bounds::centered(None, size(px(640.0), px(600.0)), cx);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(560.0), px(480.0))),
            window_decorations: Some(WindowDecorations::Client),
            titlebar: Some(TitlebarOptions {
                title: Some("Settings".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.0), px(10.0))),
            }),
            is_resizable: true,
            ..Default::default()
        };
        crate::ui::apply_window_identity(&mut options);
        let task = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| SettingsWindow::new(settings_store, editor_store, update_store, cx));
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            view
        });
        cx.spawn(async move |this, cx| {
            if let Ok(handle) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(prev) = this.settings_window.replace(handle)
                        && prev != handle
                    {
                        let _ = prev.update(cx, |_, win, _| win.remove_window());
                    }
                });
            }
        })
        .detach();
    }

    fn open_about(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.about_window {
            if handle.update(cx, |_, win, _| win.activate_window()).is_ok() {
                return;
            }
            self.about_window = None;
        }
        let update_store = self.update_store.clone();
        let settings_store = self.settings_store.clone();
        let editor_store = self.store.clone();
        let bounds = Bounds::centered(None, size(px(460.0), px(520.0)), cx);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(420.0), px(420.0))),
            window_decorations: Some(WindowDecorations::Client),
            titlebar: Some(TitlebarOptions {
                title: Some("About SMT Level Editor".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.0), px(10.0))),
            }),
            is_resizable: false,
            ..Default::default()
        };
        crate::ui::apply_window_identity(&mut options);
        let task = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| AboutWindow::new(update_store, settings_store, editor_store, cx));
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            view
        });
        cx.spawn(async move |this, cx| {
            if let Ok(handle) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(prev) = this.about_window.replace(handle)
                        && prev != handle
                    {
                        let _ = prev.update(cx, |_, win, _| win.remove_window());
                    }
                });
            }
        })
        .detach();
    }

    fn pick_and_open_midi_import(&mut self, cx: &mut Context<Self>) {
        if self.screen != AppScreen::Editor {
            return;
        }
        let start_dir = self
            .store
            .read(cx)
            .document
            .as_ref()
            .map(|d| d.level_dir.clone());
        let task = cx.background_executor().spawn(async move {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Import MIDI Notes")
                .add_filter("MIDI Files", &["mid", "midi", "smf", "kar"]);
            if let Some(dir) = start_dir {
                dialog = dialog.set_directory(dir);
            }
            let picked = dialog.pick_file()?;
            Some(parse_midi_file(&picked))
        });

        cx.spawn(async move |this, cx| {
            let Some(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(parsed) => this.open_midi_import_window(Arc::new(parsed), cx),
                Err(err) => {
                    this.store.update(cx, |s, cx| {
                        s.set_status(format!("MIDI import failed: {err}"), true, cx);
                    });
                }
            });
        })
        .detach();
    }

    fn open_midi_import_window(&mut self, parsed: Arc<ParsedMidi>, cx: &mut Context<Self>) {
        if let Some(handle) = self.midi_import_window {
            let parsed_for_update = Arc::clone(&parsed);
            if handle
                .update(cx, move |win_view, win, cx| {
                    win_view.set_midi(parsed_for_update, cx);
                    win.activate_window();
                })
                .is_ok()
            {
                return;
            }
            self.midi_import_window = None;
        }

        let editor_store = self.store.clone();
        let bounds = Bounds::centered(None, size(px(680.0), px(620.0)), cx);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(580.0), px(500.0))),
            window_decorations: Some(WindowDecorations::Client),
            titlebar: Some(TitlebarOptions {
                title: Some("Import MIDI Notes".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.0), px(10.0))),
            }),
            is_resizable: true,
            ..Default::default()
        };
        crate::ui::apply_window_identity(&mut options);
        let task = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| MidiImportWindow::new(editor_store, parsed, cx));
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            view
        });
        cx.spawn(async move |this, cx| {
            if let Ok(handle) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(prev) = this.midi_import_window.replace(handle)
                        && prev != handle
                    {
                        let _ = prev.update(cx, |_, win, _| win.remove_window());
                    }
                });
            }
        })
        .detach();
    }

    fn render_titlebar_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let update_badge = match &self.update_store.read(cx).state {
            UpdateState::Available(rel) => Some((
                format!("Update {}", rel.tag_name),
                theme::ca(0xf59e0b2a),
                theme::c(theme::WARNING),
            )),
            UpdateState::Downloading { .. } => Some((
                "Updating...".to_string(),
                theme::ca(0x4f8cff2a),
                theme::c(theme::ACCENT_PRIMARY),
            )),
            UpdateState::Installed { .. } => Some((
                "Restart to Update".to_string(),
                theme::ca(0x22c55e2a),
                theme::c(theme::SUCCESS),
            )),
            _ => None,
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .when_some(update_badge, |d, (label, bg, fg)| {
                d.child(
                    div()
                        .id("tb-update-badge")
                        .h(px(22.0))
                        .px(px(8.0))
                        .rounded(px(4.0))
                        .bg(bg)
                        .border_1()
                        .border_color(fg)
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.open_about(cx)))
                        .child(label),
                )
            })
            .when(self.screen == AppScreen::Editor, |d| {
                d.child(titlebar_action_btn("tb-import-midi", "Import MIDI").on_click(
                    cx.listener(|this, _, _, cx| this.pick_and_open_midi_import(cx)),
                ))
                .child(div().w(px(1.0)).h(px(13.0)).bg(theme::c(theme::BORDER)))
            })
            .child(titlebar_action_btn("tb-settings", "Settings").on_click(
                cx.listener(|this, _, _, cx| this.open_settings(cx)),
            ))
            .child(titlebar_action_btn("tb-about", "About").on_click(
                cx.listener(|this, _, _, cx| this.open_about(cx)),
            ))
            .into_any_element()
    }

    fn start_loading_level(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(prev) = &self.loading {
            prev.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.store.read(cx).audio.stop();

        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;

        let initial_label = path
            .parent()
            .and_then(|p| p.file_name())
            .or_else(|| path.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Level")
            .to_string();

        let level_label = Arc::new(Mutex::new(initial_label));
        let stage = Arc::new(Mutex::new("Reading level.json...".to_string()));
        let progress_permille = Arc::new(AtomicU32::new(u32::MAX));
        let cancel_flag = Arc::new(AtomicBool::new(false));

        self.loading = Some(LoadingState {
            generation,
            level_label: Arc::clone(&level_label),
            stage: Arc::clone(&stage),
            progress_permille: Arc::clone(&progress_permille),
            cancel_flag: Arc::clone(&cancel_flag),
            started_at: Instant::now(),
        });
        self.confirm_leave_dirty = false;
        self.screen = AppScreen::Loading;
        cx.notify();

        let bg_label = Arc::clone(&level_label);
        let bg_stage = Arc::clone(&stage);
        let bg_progress = Arc::clone(&progress_permille);
        let bg_cancel = Arc::clone(&cancel_flag);

        let task = cx.background_executor().spawn(async move {
            let doc = load_level(&path)?;
            if bg_cancel.load(Ordering::Relaxed) {
                return Err(anyhow::anyhow!("Loading cancelled"));
            }
            if let Ok(mut lbl) = bg_label.lock() {
                *lbl = doc.metadata.title.clone();
            }
            let audio_res = match doc.resolved_audio_path() {
                None => Some(Err("Invalid audioFile path".to_string())),
                Some(audio_path) if !audio_path.is_file() => Some(Err(format!(
                    "Audio file '{}' not found",
                    doc.metadata.audio_file
                ))),
                Some(audio_path) => {
                    if let Ok(mut st) = bg_stage.lock() {
                        *st = format!(
                            "Decoding '{}' & generating waveform...",
                            doc.metadata.audio_file
                        );
                    }
                    match decode_audio_file_with_progress(
                        &audio_path,
                        Some(&bg_progress),
                        Some(&bg_cancel),
                    ) {
                        Ok(decoded) => Some(Ok(decoded)),
                        Err(err) => {
                            if bg_cancel.load(Ordering::Relaxed) {
                                return Err(anyhow::anyhow!("Loading cancelled"));
                            }
                            Some(Err(format!("Failed to decode audio: {err}")))
                        }
                    }
                }
            };
            Ok((doc, audio_res))
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let is_current = this
                    .loading
                    .as_ref()
                    .is_some_and(|l| l.generation == generation);
                if !is_current {
                    return;
                }
                let cancelled = this
                    .loading
                    .as_ref()
                    .is_some_and(|l| l.cancel_flag.load(Ordering::Relaxed));
                this.loading = None;
                if cancelled {
                    this.screen = AppScreen::ProjectManager;
                    cx.notify();
                    return;
                }

                match result {
                    Ok((doc, audio_res)) => {
                        this.store
                            .update(cx, |s, cx| s.apply_loaded_level(doc, audio_res, cx));
                        this.screen = AppScreen::Editor;
                        this.confirm_leave_dirty = false;
                        cx.notify();
                    }
                    Err(err) => {
                        this.screen = AppScreen::ProjectManager;
                        this.project_manager.update(cx, |pm, cx| {
                            pm.set_error(format!("Failed to open level: {err}"), cx);
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn cancel_loading(&mut self, cx: &mut Context<Self>) {
        if let Some(loading) = self.loading.take() {
            loading.cancel_flag.store(true, Ordering::Relaxed);
        }
        self.screen = AppScreen::ProjectManager;
        cx.notify();
    }

    fn return_to_projects(&mut self, force: bool, cx: &mut Context<Self>) {
        let dirty = self
            .store
            .read(cx)
            .document
            .as_ref()
            .map(|d| d.dirty)
            .unwrap_or(false);
        if dirty && !force {
            self.confirm_leave_dirty = true;
            cx.notify();
            return;
        }
        self.store.read(cx).audio.pause();
        if let Some(handle) = self.midi_import_window.take() {
            let _ = handle.update(cx, |_, win, _| win.remove_window());
        }
        self.confirm_leave_dirty = false;
        self.screen = AppScreen::ProjectManager;
        self.project_manager.update(cx, |pm, cx| pm.refresh(cx));
        cx.notify();
    }

    fn save_current(&mut self, cx: &mut Context<Self>) {
        let res = self.store.update(cx, |s, cx| s.save_current(cx));
        if let Err(err) = res {
            self.store.update(cx, |s, cx| {
                s.set_status(format!("Save failed: {err}"), true, cx);
            });
        }
    }

    fn update_mixer_from_x(&mut self, ch: MixerChannel, win_x: Pixels, cx: &mut Context<Self>) {
        let bounds = match ch {
            MixerChannel::Song => self.song_slider_bounds.get(),
            MixerChannel::Notes => self.notes_slider_bounds.get(),
            MixerChannel::Metronome => self.metro_slider_bounds.get(),
        };
        let w = f32::from(bounds.size.width).max(1.0);
        let frac = ((f32::from(win_x - bounds.origin.x)) / w).clamp(0.0, 1.0);
        let gain = frac * 1.25;
        self.settings_store.update(cx, |s, cx| {
            s.update_live(cx, |cfg| match ch {
                MixerChannel::Song => cfg.song_volume = gain,
                MixerChannel::Notes => cfg.notes_volume = gain,
                MixerChannel::Metronome => cfg.metronome_volume = gain,
            });
        });
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos")
            && event.keystroke.modifiers.platform
            && event.keystroke.key == "q"
        {
            cx.quit();
            cx.stop_propagation();
            return;
        }
        let mods = &event.keystroke.modifiers;
        let ctrl = mods.control || mods.platform;
        if ctrl && event.keystroke.key == "," {
            self.open_settings(cx);
            cx.stop_propagation();
            return;
        }
        if self.screen == AppScreen::Loading {
            if event.keystroke.key == "escape" {
                self.cancel_loading(cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.screen != AppScreen::Editor {
            return;
        }
        let key = event.keystroke.key.as_str();

        if ctrl && key == "s" {
            self.save_current(cx);
            cx.stop_propagation();
            return;
        }

        if self.inspector.read(cx).any_input_focused(window, cx) {
            return;
        }

        if ctrl {
            match key {
                "z" if !mods.shift => {
                    self.store.update(cx, |s, cx| s.undo(cx));
                    cx.stop_propagation();
                }
                "y" | "z" if key == "y" || mods.shift => {
                    self.store.update(cx, |s, cx| s.redo(cx));
                    cx.stop_propagation();
                }
                "a" => {
                    self.store.update(cx, |s, cx| s.select_all(cx));
                    cx.stop_propagation();
                }
                "c" => {
                    self.store.update(cx, |s, cx| s.copy_selected(cx));
                    cx.stop_propagation();
                }
                "v" => {
                    self.store.update(cx, |s, cx| s.paste_at_playhead(cx));
                    cx.stop_propagation();
                }
                "d" => {
                    self.store.update(cx, |s, cx| s.duplicate_selected(cx));
                    cx.stop_propagation();
                }
                "i" => {
                    self.pick_and_open_midi_import(cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }

        match key {
            "space" => {
                self.store.read(cx).audio.toggle_play();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                self.store.read(cx).audio.stop();
                cx.stop_propagation();
                cx.notify();
            }
            "delete" | "backspace" => {
                self.store.update(cx, |s, cx| s.delete_selected(cx));
                cx.stop_propagation();
            }
            "escape" => {
                self.store.update(cx, |s, cx| s.clear_selection(cx));
                cx.stop_propagation();
            }
            "up" => {
                let delta = if mods.shift { 12 } else { 1 };
                self.store
                    .update(cx, |s, cx| s.transpose_selected(delta, cx));
                cx.stop_propagation();
            }
            "down" => {
                let delta = if mods.shift { -12 } else { -1 };
                self.store
                    .update(cx, |s, cx| s.transpose_selected(delta, cx));
                cx.stop_propagation();
            }
            "left" => {
                self.store.update(cx, |s, cx| s.nudge_selected(-1, cx));
                cx.stop_propagation();
            }
            "right" => {
                self.store.update(cx, |s, cx| s.nudge_selected(1, cx));
                cx.stop_propagation();
            }
            "1" => {
                self.store.update(cx, |s, cx| {
                    s.tool = EditorTool::Draw;
                    cx.notify();
                });
                cx.stop_propagation();
            }
            "2" => {
                self.store.update(cx, |s, cx| {
                    s.tool = EditorTool::Select;
                    cx.notify();
                });
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_maximized = window.is_maximized();

        if self.screen == AppScreen::ProjectManager {
            return div()
                .id("app-root")
                .track_focus(&self.focus_handle)
                .size_full()
                .bg(theme::c(theme::BG_APP))
                .flex()
                .flex_col()
                .when(!is_maximized, |d| {
                    d.border_1().border_color(theme::c(theme::BORDER))
                })
                .on_key_down(cx.listener(Self::on_key_down))
                .child(render_titlebar(
                    Some(("Projects".to_string(), false)),
                    Some(self.render_titlebar_actions(cx)),
                    window,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(self.project_manager.clone()),
                )
                .into_any_element();
        }

        if self.screen == AppScreen::Loading {
            window.request_animation_frame();
            let (label, stage, progress_raw, elapsed_secs) = if let Some(l) = &self.loading {
                let lbl = l
                    .level_label
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| "Level".to_string());
                let st = l
                    .stage
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| "Loading...".to_string());
                (
                    lbl,
                    st,
                    l.progress_permille.load(Ordering::Relaxed),
                    l.started_at.elapsed().as_secs_f32(),
                )
            } else {
                ("Level".to_string(), "Loading...".to_string(), u32::MAX, 0.0)
            };

            let is_indeterminate = progress_raw > 1000;
            let pct_display = if is_indeterminate {
                "Preparing...".to_string()
            } else {
                format!("{}%", (progress_raw / 10).min(100))
            };
            let fill_frac = if is_indeterminate {
                0.35f32
            } else {
                (progress_raw as f32 / 1000.0).clamp(0.0, 1.0)
            };
            let indet_offset = if is_indeterminate {
                let t = (elapsed_secs * 1.35).sin() * 0.5 + 0.5;
                t * 0.65
            } else {
                0.0
            };

            return div()
                .id("app-root")
                .track_focus(&self.focus_handle)
                .size_full()
                .bg(theme::c(theme::BG_APP))
                .flex()
                .flex_col()
                .when(!is_maximized, |d| {
                    d.border_1().border_color(theme::c(theme::BORDER))
                })
                .on_key_down(cx.listener(Self::on_key_down))
                .child(render_titlebar(
                    Some(("Loading Level...".to_string(), false)),
                    Some(self.render_titlebar_actions(cx)),
                    window,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                    div()
                        .w(px(420.0))
                        .p(px(28.0))
                        .rounded(px(12.0))
                        .bg(theme::c(theme::BG_PANEL))
                        .border_1()
                        .border_color(theme::c(theme::BORDER))
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(theme::ACCENT_PRIMARY))
                                        .child("LOADING LEVEL"),
                                )
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::c(theme::TEXT_PRIMARY))
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::c(theme::TEXT_MUTED))
                                        .child(stage),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(10.0))
                                        .rounded(px(5.0))
                                        .bg(theme::c(theme::BG_INPUT))
                                        .border_1()
                                        .border_color(theme::c(theme::BORDER_SUBTLE))
                                        .overflow_hidden()
                                        .child(
                                            canvas(
                                                |_, _, _| {},
                                                move |bounds, _, window, _| {
                                                    let w = f32::from(bounds.size.width);
                                                    let h = f32::from(bounds.size.height);
                                                    let bar_w = (w * fill_frac).max(16.0).min(w);
                                                    let bar_x = f32::from(bounds.origin.x)
                                                        + w * indet_offset;
                                                    window.paint_quad(
                                                        fill(
                                                            Bounds {
                                                                origin: point(
                                                                    px(bar_x),
                                                                    bounds.origin.y,
                                                                ),
                                                                size: size(px(bar_w), px(h)),
                                                            },
                                                            theme::c(theme::ACCENT_PRIMARY),
                                                        )
                                                        .corner_radii(px(4.0)),
                                                    );
                                                },
                                            )
                                            .size_full(),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .justify_between()
                                        .text_xs()
                                        .text_color(theme::c(theme::TEXT_MUTED))
                                        .child(format!("{elapsed_secs:.1}s"))
                                        .child(pct_display),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_end()
                                .child(toolbar_btn("loading-cancel", "Cancel").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.cancel_loading(cx);
                                    }),
                                )),
                        ),
                    ),
                )
                .into_any_element();
        }

        let store = self.store.read(cx);
        let is_playing = store.audio.is_playing();
        if is_playing {
            window.request_animation_frame();
        }

        let (title, artist, dirty, can_undo, can_redo, bpm, offset_ms) =
            if let Some(doc) = &store.document {
                (
                    doc.metadata.title.clone(),
                    doc.metadata.artist.clone(),
                    doc.dirty,
                    doc.history.can_undo(),
                    doc.history.can_redo(),
                    doc.metadata.bpm,
                    doc.metadata.audio_offset_ms,
                )
            } else {
                (
                    "No Level".to_string(),
                    String::new(),
                    false,
                    false,
                    false,
                    120,
                    0,
                )
            };

        let tool = store.tool;
        let snap = store.snap;
        let show_waveform = store.show_waveform;
        let show_inspector = store.show_inspector;
        let follow_playhead = store.follow_playhead;
        let status_message = store.status_message.clone();

        let pos_ms = store.audio.position_ms();
        let total_ms = store.audio.timeline_end_ms();
        let has_audio_device = store.audio.has_device();
        let (bar, beat, sub) = ms_to_bar_beat(pos_ms - offset_ms as f64, bpm);

        let master_muted = store.audio.master_muted();
        let song_gain = store.audio.song_gain();
        let song_muted = store.audio.song_muted();
        let notes_gain = store.audio.notes_gain();
        let notes_muted = store.audio.notes_muted();
        let metro_enabled = store.audio.metronome_enabled();
        let metro_gain = store.audio.metronome_gain();

        let titlebar_subtitle = if artist.is_empty() {
            format!("{title} · {bpm} BPM")
        } else {
            format!("{title} — {artist} · {bpm} BPM")
        };

        div()
            .id("app-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme::c(theme::BG_APP))
            .flex()
            .flex_col()
            .when(!is_maximized, |d| {
                d.border_1().border_color(theme::c(theme::BORDER))
            })
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(ch) = this.dragging_mixer {
                    this.update_mixer_from_x(ch, event.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_mixer.take().is_some() {
                        this.settings_store.update(cx, |s, cx| s.save_now(cx));
                    }
                }),
            )
            // === CUSTOM WINDOW TITLEBAR ===
            .child(render_titlebar(
                Some((titlebar_subtitle, dirty)),
                Some(self.render_titlebar_actions(cx)),
                window,
            ))
            // === TOP TOOLBAR ===
            .child(
                div()
                    .w_full()
                    .h(px(46.0))
                    .px(px(12.0))
                    .bg(theme::c(theme::BG_PANEL))
                    .border_b_1()
                    .border_color(theme::c(theme::BORDER))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    // Left group: Projects, Title, Save, Undo/Redo
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(toolbar_btn("tb-projects", "← Projects").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.return_to_projects(false, cx);
                                },
                            )))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(6.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::c(theme::TEXT_PRIMARY))
                                            .child(title),
                                    )
                                    .when(!artist.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::TEXT_MUTED))
                                                .child(format!("— {artist}")),
                                        )
                                    })
                                    .when(dirty, |d| {
                                        d.child(
                                            div()
                                                .w(px(7.0))
                                                .h(px(7.0))
                                                .rounded(px(4.0))
                                                .bg(theme::c(theme::WARNING)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("tb-save")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .rounded(px(5.0))
                                    .bg(if dirty {
                                        theme::c(theme::ACCENT_PRIMARY)
                                    } else {
                                        theme::c(theme::BG_ELEVATED)
                                    })
                                    .border_1()
                                    .border_color(if dirty {
                                        theme::c(theme::ACCENT_PRIMARY)
                                    } else {
                                        theme::c(theme::BORDER)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if dirty {
                                        rgb(0xffffff)
                                    } else {
                                        theme::c(theme::TEXT_PRIMARY)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.save_current(cx)))
                                    .child("Save"),
                            )
                            .child(
                                toolbar_btn("tb-undo", "Undo")
                                    .opacity(if can_undo { 1.0 } else { 0.45 })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.store.update(cx, |s, cx| s.undo(cx));
                                    })),
                            )
                            .child(
                                toolbar_btn("tb-redo", "Redo")
                                    .opacity(if can_redo { 1.0 } else { 0.45 })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.store.update(cx, |s, cx| s.redo(cx));
                                    })),
                            ),
                    )
                    // Center group: Tool + Snap Pills
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .rounded(px(5.0))
                                    .bg(theme::c(theme::BG_INPUT))
                                    .border_1()
                                    .border_color(theme::c(theme::BORDER))
                                    .p(px(2.0))
                                    .gap(px(2.0))
                                    .child(pill_btn("tool-draw", "Draw", tool == EditorTool::Draw).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.store.update(cx, |s, cx| {
                                                s.tool = EditorTool::Draw;
                                                cx.notify();
                                            });
                                        }),
                                    ))
                                    .child(pill_btn("tool-sel", "Select", tool == EditorTool::Select).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.store.update(cx, |s, cx| {
                                                s.tool = EditorTool::Select;
                                                cx.notify();
                                            });
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .rounded(px(5.0))
                                    .bg(theme::c(theme::BG_INPUT))
                                    .border_1()
                                    .border_color(theme::c(theme::BORDER))
                                    .p(px(2.0))
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .text_xs()
                                            .text_color(theme::c(theme::TEXT_MUTED))
                                            .child("Snap"),
                                    )
                                    .children(SnapDivision::ALL.iter().enumerate().map(|(i, &div_opt)| {
                                        pill_btn(("snap", i), div_opt.label(), snap == div_opt)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.store.update(cx, |s, cx| {
                                                    s.snap = div_opt;
                                                    cx.notify();
                                                });
                                            }))
                                    })),
                            ),
                    )
                    // Right group: Zoom / Fit / Wave / Inspector
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(toolbar_btn("tb-zout", "Zoom -").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.piano_roll
                                        .update(cx, |pr, cx| pr.zoom_horizontal(0.75, None, cx));
                                },
                            )))
                            .child(toolbar_btn("tb-zin", "Zoom +").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.piano_roll
                                        .update(cx, |pr, cx| pr.zoom_horizontal(1.33, None, cx));
                                },
                            )))
                            .child(toolbar_btn("tb-fit", "Fit").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.piano_roll
                                        .update(cx, |pr, cx| pr.center_on_content(true, cx));
                                },
                            )))
                            .child(
                                pill_btn("tb-wave", "Wave", show_waveform).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let next = !this.store.read(cx).show_waveform;
                                        this.store.update(cx, |s, cx| {
                                            s.show_waveform = next;
                                            cx.notify();
                                        });
                                        this.settings_store.update(cx, |s, cx| {
                                            s.update_and_save(cx, |cfg| cfg.show_waveform = next);
                                        });
                                    },
                                )),
                            )
                            .child(
                                pill_btn("tb-insp", "Inspector", show_inspector).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.store.read(cx).show_inspector;
                                        this.store.update(cx, |s, cx| {
                                            s.show_inspector = next;
                                            cx.notify();
                                        });
                                        this.settings_store.update(cx, |s, cx| {
                                            s.update_and_save(cx, |cfg| cfg.show_inspector = next);
                                        });
                                    }),
                                ),
                            ),
                    ),
            )
            // Optional unsaved-changes confirmation banner
            .when(self.confirm_leave_dirty, |d| {
                d.child(
                    div()
                        .w_full()
                        .px(px(14.0))
                        .py(px(8.0))
                        .bg(theme::ca(0xf59e0b24))
                        .border_b_1()
                        .border_color(theme::c(theme::WARNING))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(theme::WARNING))
                                .child("You have unsaved changes. Save before returning to Projects?"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .child(
                                    toolbar_btn("leave-save", "Save & Leave")
                                        .bg(theme::c(theme::SUCCESS))
                                        .text_color(rgb(0x0b1116))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_current(cx);
                                            this.return_to_projects(true, cx);
                                        })),
                                )
                                .child(
                                    toolbar_btn("leave-discard", "Discard")
                                        .text_color(theme::c(theme::DANGER))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.return_to_projects(true, cx);
                                        })),
                                )
                                .child(toolbar_btn("leave-cancel", "Cancel").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.confirm_leave_dirty = false;
                                        cx.notify();
                                    },
                                ))),
                        ),
                )
            })
            // === MAIN WORKSPACE ===
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_h(px(200.0))
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(div().flex_1().h_full().child(self.piano_roll.clone()))
                    .when(show_inspector, |d| d.child(self.inspector.clone())),
            )
            // === BOTTOM TRANSPORT & MIXER BAR ===
            .child(
                div()
                    .w_full()
                    .h(px(52.0))
                    .px(px(14.0))
                    .bg(theme::c(theme::BG_PANEL))
                    .border_t_1()
                    .border_color(theme::c(theme::BORDER))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    // Transport controls + timecode
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(toolbar_btn("tr-stop", "Stop").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.store.read(cx).audio.stop();
                                    cx.notify();
                                },
                            )))
                            .child(
                                div()
                                    .id("tr-play")
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .rounded(px(5.0))
                                    .bg(if is_playing {
                                        theme::c(theme::SUCCESS)
                                    } else {
                                        theme::c(theme::ACCENT_PRIMARY)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if is_playing {
                                        rgb(0x0b1116)
                                    } else {
                                        rgb(0xffffff)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.store.read(cx).audio.toggle_play();
                                        cx.notify();
                                    }))
                                    .child(if is_playing { "Pause" } else { "Play" }),
                            )
                            .child(toolbar_btn("tr-back5", "-5s").on_click(cx.listener(
                                |this, _, _, cx| {
                                    let audio = this.store.read(cx).audio.clone();
                                    audio.seek_ms(audio.position_ms() - 5000.0);
                                    cx.notify();
                                },
                            )))
                            .child(toolbar_btn("tr-fwd5", "+5s").on_click(cx.listener(
                                |this, _, _, cx| {
                                    let audio = this.store.read(cx).audio.clone();
                                    audio.seek_ms(audio.position_ms() + 5000.0);
                                    cx.notify();
                                },
                            )))
                            .child(
                                pill_btn("tr-follow", "Follow", follow_playhead).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.store.read(cx).follow_playhead;
                                        this.store.update(cx, |s, cx| {
                                            s.follow_playhead = next;
                                            cx.notify();
                                        });
                                        this.settings_store.update(cx, |s, cx| {
                                            s.update_and_save(cx, |cfg| cfg.follow_playhead = next);
                                        });
                                    }),
                                ),
                            )
                            .child(
                                div()
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(theme::c(theme::BG_INPUT))
                                    .border_1()
                                    .border_color(theme::c(theme::BORDER_SUBTLE))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(theme::TEXT_PRIMARY))
                                            .child(format!(
                                                "{} / {}",
                                                format_timecode(pos_ms),
                                                format_timecode(total_ms)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(theme::TEXT_MUTED))
                                            .child(format!("Bar {bar}:{beat}.{sub}")),
                                    ),
                            )
                            .when(master_muted, |d| {
                                d.child(
                                    div()
                                        .id("tr-master-muted")
                                        .h(px(22.0))
                                        .px(px(8.0))
                                        .rounded(px(4.0))
                                        .bg(theme::ca(0xef444426))
                                        .border_1()
                                        .border_color(theme::c(theme::DANGER))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(theme::DANGER))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_settings(cx);
                                        }))
                                        .child("Master Muted"),
                                )
                            })
                            .when(!has_audio_device, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::c(theme::WARNING))
                                        .child("No audio device (virtual clock)"),
                                )
                            })
                            .when_some(status_message, |d, (msg, is_err)| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(if is_err {
                                            theme::c(theme::DANGER)
                                        } else {
                                            theme::c(theme::TEXT_SECONDARY)
                                        })
                                        .child(msg),
                                )
                            }),
                    )
                    // Mixer strips: Song, Notes, Click
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(14.0))
                            .child(self.render_mixer_strip(
                                "mix-song",
                                "Song",
                                !song_muted,
                                song_gain,
                                MixerChannel::Song,
                                Rc::clone(&self.song_slider_bounds),
                                cx,
                            ))
                            .child(self.render_mixer_strip(
                                "mix-notes",
                                "Notes",
                                !notes_muted,
                                notes_gain,
                                MixerChannel::Notes,
                                Rc::clone(&self.notes_slider_bounds),
                                cx,
                            ))
                            .child(self.render_mixer_strip(
                                "mix-metro",
                                "Click",
                                metro_enabled,
                                metro_gain,
                                MixerChannel::Metronome,
                                Rc::clone(&self.metro_slider_bounds),
                                cx,
                            )),
                    ),
            )
            .into_any_element()
    }
}

impl AppView {
    fn render_mixer_strip(
        &self,
        id: &'static str,
        label: &'static str,
        active: bool,
        gain: f32,
        channel: MixerChannel,
        bounds_cell: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let pct = (gain / 1.25).clamp(0.0, 1.0);
        let fill_color = if active {
            match channel {
                MixerChannel::Song => theme::c(theme::ACCENT_WAVEFORM),
                MixerChannel::Notes => theme::c(theme::ACCENT_NOTE),
                MixerChannel::Metronome => theme::c(theme::ACCENT_ZERO_MARKER),
            }
        } else {
            theme::c(theme::TEXT_MUTED)
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                pill_btn((id, 1usize), label, active).on_click(cx.listener(move |this, _, _, cx| {
                    let audio = this.store.read(cx).audio.clone();
                    match channel {
                        MixerChannel::Song => audio.set_song_muted(!audio.song_muted()),
                        MixerChannel::Notes => audio.set_notes_muted(!audio.notes_muted()),
                        MixerChannel::Metronome => {
                            audio.set_metronome_enabled(!audio.metronome_enabled());
                        }
                    }
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id((id, 2usize))
                    .w(px(76.0))
                    .h(px(18.0))
                    .rounded(px(4.0))
                    .bg(theme::c(theme::BG_INPUT))
                    .border_1()
                    .border_color(theme::c(theme::BORDER))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.dragging_mixer = Some(channel);
                            this.update_mixer_from_x(channel, event.position.x, cx);
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(bounds);
                            },
                            move |bounds, _, window, _| {
                                let inner_w = (f32::from(bounds.size.width) - 4.0).max(0.0);
                                let fill_w = inner_w * pct;
                                if fill_w > 0.5 {
                                    window.paint_quad(
                                        fill(
                                            Bounds {
                                                origin: point(
                                                    bounds.origin.x + px(2.0),
                                                    bounds.origin.y + px(3.0),
                                                ),
                                                size: size(
                                                    px(fill_w),
                                                    bounds.size.height - px(6.0),
                                                ),
                                            },
                                            fill_color,
                                        )
                                        .corner_radii(px(2.0)),
                                    );
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
    }
}

fn titlebar_action_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(22.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .flex()
        .items_center()
        .text_xs()
        .text_color(theme::c(theme::TEXT_SECONDARY))
        .cursor_pointer()
        .child(label.into())
}

fn toolbar_btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(9.0))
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

fn pill_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(if active {
            theme::c(theme::ACCENT_PRIMARY)
        } else {
            theme::c(theme::BG_ELEVATED)
        })
        .hover(|s| {
            if active {
                s.bg(theme::c(theme::ACCENT_PRIMARY_HOVER))
            } else {
                s.bg(theme::c(theme::BG_ELEVATED_HOVER))
            }
        })
        .flex()
        .items_center()
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active {
            rgb(0xffffff)
        } else {
            theme::c(theme::TEXT_SECONDARY)
        })
        .cursor_pointer()
        .child(label.into())
}
