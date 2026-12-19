use crate::level::{SnapDivision, format_timecode, midi_note_name};
use crate::midi::{MidiImportMode, MidiImportOptions, ParsedMidi, parse_midi_file};
use crate::theme;
use crate::ui::about_window::{dialog_btn, dialog_primary_btn};
use crate::ui::store::EditorStore;
use crate::ui::text_input::{InputMode, TextInput};
use crate::ui::titlebar::render_dialog_titlebar;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::HashSet;
use std::sync::Arc;

pub struct MidiImportWindow {
    focus_handle: FocusHandle,
    editor_store: Entity<EditorStore>,
    parsed: Arc<ParsedMidi>,
    selected_tracks: HashSet<usize>,
    mode: MidiImportMode,
    offset_input: Entity<TextInput>,
    transpose_input: Entity<TextInput>,
    trim_leading_silence: bool,
    import_lyrics: bool,
    quantize_to_snap: bool,
    apply_midi_bpm: bool,
    error_message: Option<String>,
}

impl Focusable for MidiImportWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MidiImportWindow {
    pub fn new(
        editor_store: Entity<EditorStore>,
        parsed: Arc<ParsedMidi>,
        cx: &mut Context<Self>,
    ) -> Self {
        let offset_input = cx.new(|cx| TextInput::new(cx, "0", "0", InputMode::SignedInt));
        let transpose_input = cx.new(|cx| TextInput::new(cx, "0", "0", InputMode::SignedInt));

        cx.observe(&editor_store, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&offset_input, |_, _, _, cx| cx.notify()).detach();
        cx.subscribe(&transpose_input, |_, _, _, cx| cx.notify()).detach();

        let mut selected_tracks = HashSet::new();
        if let Some(id) = parsed.recommended_track_id() {
            selected_tracks.insert(id);
        }

        let apply_midi_bpm = Self::default_apply_bpm(&editor_store, &parsed, cx);

        Self {
            focus_handle: cx.focus_handle(),
            editor_store,
            parsed,
            selected_tracks,
            mode: MidiImportMode::Replace,
            offset_input,
            transpose_input,
            trim_leading_silence: false,
            import_lyrics: true,
            quantize_to_snap: false,
            apply_midi_bpm,
            error_message: None,
        }
    }

    pub fn set_midi(&mut self, parsed: Arc<ParsedMidi>, cx: &mut Context<Self>) {
        self.selected_tracks.clear();
        if let Some(id) = parsed.recommended_track_id() {
            self.selected_tracks.insert(id);
        }
        self.apply_midi_bpm = Self::default_apply_bpm(&self.editor_store, &parsed, cx);
        self.parsed = parsed;
        self.error_message = None;
        cx.notify();
    }

    fn default_apply_bpm(
        editor_store: &Entity<EditorStore>,
        parsed: &ParsedMidi,
        cx: &App,
    ) -> bool {
        let Some(midi_bpm) = parsed.initial_bpm else {
            return false;
        };
        let store = editor_store.read(cx);
        store
            .document
            .as_ref()
            .is_some_and(|d| d.notes.is_empty() && d.metadata.bpm != midi_bpm)
    }

    fn current_options(&self, cx: &App) -> MidiImportOptions {
        let offset_ms = self
            .offset_input
            .read(cx)
            .value()
            .parse::<i32>()
            .unwrap_or(0);
        let transpose_semitones = self
            .transpose_input
            .read(cx)
            .value()
            .parse::<i32>()
            .unwrap_or(0);
        let snap = self.editor_store.read(cx).snap;
        let quantize_snap = if self.quantize_to_snap && snap != SnapDivision::Off {
            Some(snap)
        } else {
            None
        };
        MidiImportOptions {
            mode: self.mode,
            offset_ms,
            trim_leading_silence: self.trim_leading_silence,
            transpose_semitones,
            import_lyrics: self.import_lyrics,
            quantize_snap,
            apply_midi_bpm: self.apply_midi_bpm && self.parsed.initial_bpm.is_some(),
        }
    }

    fn change_file(&mut self, cx: &mut Context<Self>) {
        let start_dir = self.parsed.path.parent().map(|p| p.to_path_buf());
        let task = cx.background_executor().spawn(async move {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Choose MIDI File")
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
                Ok(parsed) => this.set_midi(Arc::new(parsed), cx),
                Err(err) => {
                    this.error_message = Some(format!("Failed to parse MIDI: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_track(&mut self, track_id: usize, cx: &mut Context<Self>) {
        if !self.selected_tracks.remove(&track_id) {
            self.selected_tracks.insert(track_id);
        }
        cx.notify();
    }

    fn select_only_track(&mut self, track_id: usize, cx: &mut Context<Self>) {
        self.selected_tracks.clear();
        self.selected_tracks.insert(track_id);
        cx.notify();
    }

    fn set_transpose(&mut self, semitones: i32, cx: &mut Context<Self>) {
        self.transpose_input
            .update(cx, |input, cx| input.set_value(semitones.to_string(), cx));
        cx.notify();
    }

    fn perform_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_tracks.is_empty() {
            return;
        }
        let current_bpm = self
            .editor_store
            .read(cx)
            .document
            .as_ref()
            .map(|d| d.metadata.bpm)
            .unwrap_or(120);
        let options = self.current_options(cx);
        let notes = self
            .parsed
            .build_import_notes(&self.selected_tracks, &options, current_bpm);
        if notes.is_empty() {
            self.error_message = Some(
                "No playable notes remain with the current selection and offset.".to_string(),
            );
            cx.notify();
            return;
        }

        let new_bpm = if options.apply_midi_bpm {
            self.parsed.initial_bpm
        } else {
            None
        };

        let selected_list: Vec<_> = self
            .parsed
            .tracks
            .iter()
            .filter(|t| self.selected_tracks.contains(&t.id))
            .collect();
        let source_summary = if selected_list.len() == 1 {
            format!("{} ({})", selected_list[0].display_name(), self.parsed.file_name)
        } else {
            format!("{} ({} tracks)", self.parsed.file_name, selected_list.len())
        };

        let mode = options.mode;
        self.editor_store.update(cx, |store, cx| {
            store.import_notes(notes, mode, new_bpm, &source_summary, cx);
        });
        window.remove_window();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            let input_focused = self.offset_input.read(cx).is_focused(window)
                || self.transpose_input.read(cx).is_focused(window);
            if !input_focused {
                window.remove_window();
            }
        }
    }
}

impl Render for MidiImportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_maximized = window.is_maximized();
        let (existing_note_count, current_level_bpm, snap) = {
            let store = self.editor_store.read(cx);
            let (count, bpm) = store
                .document
                .as_ref()
                .map(|d| (d.notes.len(), d.metadata.bpm))
                .unwrap_or((0, 120));
            (count, bpm, store.snap)
        };

        let options = self.current_options(cx);
        let preview_notes =
            self.parsed
                .build_import_notes(&self.selected_tracks, &options, current_level_bpm);
        let import_count = preview_notes.len();
        let selected_lyric_count: usize = self
            .parsed
            .tracks
            .iter()
            .filter(|t| self.selected_tracks.contains(&t.id))
            .map(|t| t.lyric_count)
            .sum();

        let format_label = match self.parsed.format {
            0 => "SMF 0",
            1 => "SMF 1",
            2 => "SMF 2",
            _ => "SMF",
        };
        let bpm_label = match self.parsed.initial_bpm {
            Some(bpm) if self.parsed.has_tempo_changes => format!("{bpm} BPM (variable)"),
            Some(bpm) => format!("{bpm} BPM"),
            None => "SMPTE timing".to_string(),
        };
        let track_count_label = if self.parsed.tracks.len() == 1 {
            "1 note track".to_string()
        } else {
            format!("{} note tracks", self.parsed.tracks.len())
        };
        let file_meta = format!(
            "{format_label} · {track_count_label} · {bpm_label} · {}",
            format_timecode(self.parsed.duration_ms as f64)
        );
        let split_notice = self.parsed.format == 0 && self.parsed.tracks.len() > 1;

        let preview_points: Vec<(i32, i32, i32)> = preview_notes
            .iter()
            .map(|n| (n.onset_ms, n.offset_ms, n.pitch))
            .collect();

        let can_import = !self.selected_tracks.is_empty() && import_count > 0;
        let tracks_len = self.parsed.tracks.len();
        let selected_count = self.selected_tracks.len();

        let mode_label = if self.mode == MidiImportMode::Replace {
            "Replace"
        } else {
            "Merge"
        };
        let footer_summary = if self.parsed.tracks.is_empty() {
            "No playable tracks found in this MIDI file.".to_string()
        } else if selected_count == 0 {
            "Select at least one track to import.".to_string()
        } else if import_count == 0 {
            "No notes remain after applying offset.".to_string()
        } else {
            format!(
                "{mode_label}: {import_count} note(s) from {selected_count} track(s)"
            )
        };

        div()
            .id("midi-import-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme::c(theme::BG_APP))
            .flex()
            .flex_col()
            .when(!is_maximized, |d| {
                d.border_1().border_color(theme::c(theme::BORDER))
            })
            .on_key_down(cx.listener(Self::on_key_down))
            .child(render_dialog_titlebar("Import MIDI Notes", window))
            // === MAIN CONTENT ===
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    // File Header Card
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(theme::c(theme::BG_PANEL))
                            .border_1()
                            .border_color(theme::c(theme::BORDER))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::c(theme::TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .child(self.parsed.file_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(theme::TEXT_MUTED))
                                            .child(file_meta),
                                    )
                                    .when(split_notice, |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::ACCENT_WAVEFORM))
                                                .child("Format 0 file split by MIDI channel for easier selection."),
                                        )
                                    }),
                            )
                            .child(
                                dialog_btn("midi-change-file", "Change File...")
                                    .on_click(cx.listener(|this, _, _, cx| this.change_file(cx))),
                            ),
                    )
                    // Error banner (optional)
                    .when_some(self.error_message.clone(), |d, err| {
                        d.child(
                            div()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(theme::ca(0xef444422))
                                .border_1()
                                .border_color(theme::ca(0xef444466))
                                .text_xs()
                                .text_color(theme::c(theme::DANGER))
                                .child(err),
                        )
                    })
                    // Track Selector Card
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(140.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(theme::c(theme::BG_PANEL))
                            .border_1()
                            .border_color(theme::c(theme::BORDER))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::c(theme::TEXT_SECONDARY))
                                                    .child("SELECT TRACKS"),
                                            )
                                            .when(tracks_len > 1, |d| {
                                                d.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::c(theme::TEXT_MUTED))
                                                        .child("Click to pick · Ctrl+Click or checkbox for multiple"),
                                                )
                                            }),
                                    )
                                    .when(tracks_len > 1, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap(px(4.0))
                                                .child(
                                                    mini_btn("midi-sel-all", "All").on_click(
                                                        cx.listener(|this, _, _, cx| {
                                                            this.selected_tracks = this
                                                                .parsed
                                                                .tracks
                                                                .iter()
                                                                .map(|t| t.id)
                                                                .collect();
                                                            cx.notify();
                                                        }),
                                                    ),
                                                )
                                                .child(
                                                    mini_btn("midi-sel-clear", "Clear").on_click(
                                                        cx.listener(|this, _, _, cx| {
                                                            this.selected_tracks.clear();
                                                            cx.notify();
                                                        }),
                                                    ),
                                                ),
                                        )
                                    }),
                            )
                            .child(if self.parsed.tracks.is_empty() {
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child("No tracks with note events were found in this MIDI file.")
                                    .into_any_element()
                            } else {
                                let tracks = self.parsed.tracks.clone();
                                div()
                                    .id("midi-track-list")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .pr(px(2.0))
                                    .children(tracks.into_iter().map(|track| {
                                        let track_id = track.id;
                                        let is_selected = self.selected_tracks.contains(&track_id);
                                        let range_label = format!(
                                            "{}–{}",
                                            midi_note_name(track.min_pitch),
                                            midi_note_name(track.max_pitch)
                                        );
                                        let span_label = format!(
                                            "{}–{}",
                                            format_timecode(track.first_onset_ms as f64),
                                            format_timecode(track.last_offset_ms as f64)
                                        );
                                        let subtitle = format!(
                                            "{} · {} notes · {} · {}",
                                            track.channel_summary(),
                                            track.notes.len(),
                                            range_label,
                                            span_label
                                        );

                                        div()
                                            .id(("midi-track-row", track_id))
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(8.0))
                                            .rounded(px(6.0))
                                            .bg(if is_selected {
                                                theme::ca(0x4f8cff22)
                                            } else {
                                                theme::c(theme::BG_ELEVATED)
                                            })
                                            .hover(|s| {
                                                if is_selected {
                                                    s.bg(theme::ca(0x4f8cff2e))
                                                } else {
                                                    s.bg(theme::c(theme::BG_ELEVATED_HOVER))
                                                }
                                            })
                                            .border_1()
                                            .border_color(if is_selected {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BORDER_SUBTLE)
                                            })
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(10.0))
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                                    let multi = event.modifiers.control
                                                        || event.modifiers.platform;
                                                    if multi {
                                                        this.toggle_track(track_id, cx);
                                                    } else {
                                                        this.select_only_track(track_id, cx);
                                                    }
                                                }),
                                            )
                                            // Checkbox
                                            .child(
                                                div()
                                                    .id(("midi-track-chk", track_id))
                                                    .w(px(16.0))
                                                    .h(px(16.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(4.0))
                                                    .bg(if is_selected {
                                                        theme::c(theme::ACCENT_PRIMARY)
                                                    } else {
                                                        theme::c(theme::BG_INPUT)
                                                    })
                                                    .border_1()
                                                    .border_color(if is_selected {
                                                        theme::c(theme::ACCENT_PRIMARY)
                                                    } else {
                                                        theme::c(theme::BORDER)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.toggle_track(track_id, cx);
                                                        }),
                                                    )
                                                    .when(is_selected, |d| d.child("✓")),
                                            )
                                            // Track #
                                            .child(
                                                div()
                                                    .w(px(26.0))
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .text_color(theme::c(theme::TEXT_MUTED))
                                                    .child(format!("#{}", track.track_number)),
                                            )
                                            // Track info
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(theme::c(
                                                                        theme::TEXT_PRIMARY,
                                                                    ))
                                                                    .child(track.display_name()),
                                                            )
                                                            .when(track.is_percussion, |d| {
                                                                d.child(badge(
                                                                    "Drums",
                                                                    theme::ca(0xf59e0b24),
                                                                    theme::c(theme::WARNING),
                                                                ))
                                                            })
                                                            .when(track.lyric_count > 0, |d| {
                                                                d.child(badge(
                                                                    format!(
                                                                        "{} lyrics",
                                                                        track.lyric_count
                                                                    ),
                                                                    theme::ca(0x4f8cff24),
                                                                    theme::c(theme::ACCENT_PRIMARY),
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme::c(theme::TEXT_MUTED))
                                                            .child(subtitle),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // Mini Piano-Roll Preview
                    .child(
                        div()
                            .w_full()
                            .h(px(60.0))
                            .flex_shrink_0()
                            .rounded(px(6.0))
                            .bg(theme::c(theme::BG_CANVAS))
                            .border_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .overflow_hidden()
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, _| {
                                        if preview_points.is_empty() {
                                            return;
                                        }
                                        let min_t = preview_points
                                            .iter()
                                            .map(|p| p.0)
                                            .min()
                                            .unwrap_or(0) as f32;
                                        let max_t = preview_points
                                            .iter()
                                            .map(|p| p.1)
                                            .max()
                                            .unwrap_or(1000) as f32;
                                        let span_t = (max_t - min_t).max(1.0);

                                        let min_p = preview_points
                                            .iter()
                                            .map(|p| p.2)
                                            .min()
                                            .unwrap_or(60) as f32;
                                        let max_p = preview_points
                                            .iter()
                                            .map(|p| p.2)
                                            .max()
                                            .unwrap_or(72) as f32;
                                        let span_p = (max_p - min_p + 2.0).max(6.0);

                                        let pad_x = 6.0;
                                        let pad_y = 6.0;
                                        let inner_w =
                                            (f32::from(bounds.size.width) - pad_x * 2.0).max(1.0);
                                        let inner_h =
                                            (f32::from(bounds.size.height) - pad_y * 2.0).max(1.0);
                                        let origin_x = f32::from(bounds.origin.x) + pad_x;
                                        let origin_y = f32::from(bounds.origin.y) + pad_y;
                                        let note_h = (inner_h / span_p).clamp(2.0, 6.0);
                                        let color = theme::c(theme::ACCENT_NOTE);

                                        for (onset, offset, pitch) in &preview_points {
                                            let x = origin_x
                                                + ((*onset as f32 - min_t) / span_t) * inner_w;
                                            let w = (((*offset - *onset) as f32 / span_t) * inner_w)
                                                .max(2.0);
                                            let norm_y = ((*pitch as f32 - min_p + 1.0) / span_p)
                                                .clamp(0.0, 1.0);
                                            let y = origin_y + (1.0 - norm_y) * (inner_h - note_h);
                                            window.paint_quad(
                                                fill(
                                                    Bounds {
                                                        origin: point(px(x), px(y)),
                                                        size: size(px(w), px(note_h)),
                                                    },
                                                    color,
                                                )
                                                .corner_radii(px(1.0)),
                                            );
                                        }
                                    },
                                )
                                .size_full(),
                            ),
                    )
                    // Import Options Card
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(theme::c(theme::BG_PANEL))
                            .border_1()
                            .border_color(theme::c(theme::BORDER))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            // Mode row
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(theme::TEXT_SECONDARY))
                                                    .child("Import Mode"),
                                            )
                                            .when(existing_note_count > 0, |d| {
                                                d.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::c(theme::TEXT_MUTED))
                                                        .child(format!(
                                                            "({existing_note_count} existing)"
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(4.0))
                                            .child(
                                                opt_pill(
                                                    "midi-mode-replace",
                                                    "Replace existing notes",
                                                    self.mode == MidiImportMode::Replace,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mode = MidiImportMode::Replace;
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                opt_pill(
                                                    "midi-mode-merge",
                                                    "Merge with existing",
                                                    self.mode == MidiImportMode::Merge,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mode = MidiImportMode::Merge;
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            // Offset & Transpose row
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(14.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(theme::TEXT_MUTED))
                                                    .child("Offset (ms)"),
                                            )
                                            .child(
                                                div().w(px(96.0)).child(self.offset_input.clone()),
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
                                                    .text_xs()
                                                    .text_color(theme::c(theme::TEXT_MUTED))
                                                    .child("Transpose"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(68.0))
                                                    .child(self.transpose_input.clone()),
                                            )
                                            .child(
                                                mini_btn("midi-tr-m12", "-12").on_click(
                                                    cx.listener(|this, _, _, cx| {
                                                        this.set_transpose(-12, cx);
                                                    }),
                                                ),
                                            )
                                            .child(
                                                mini_btn("midi-tr-0", "0").on_click(cx.listener(
                                                    |this, _, _, cx| {
                                                        this.set_transpose(0, cx);
                                                    },
                                                )),
                                            )
                                            .child(
                                                mini_btn("midi-tr-p12", "+12").on_click(
                                                    cx.listener(|this, _, _, cx| {
                                                        this.set_transpose(12, cx);
                                                    }),
                                                ),
                                            ),
                                    ),
                            )
                            // Toggle chips row
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        opt_pill(
                                            "midi-opt-trim",
                                            "Trim leading silence",
                                            self.trim_leading_silence,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trim_leading_silence = !this.trim_leading_silence;
                                            cx.notify();
                                        })),
                                    )
                                    .when_some(self.parsed.initial_bpm, |d, bpm| {
                                        d.child(
                                            opt_pill(
                                                "midi-opt-bpm",
                                                format!("Update BPM to {bpm}"),
                                                self.apply_midi_bpm,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_midi_bpm = !this.apply_midi_bpm;
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(selected_lyric_count > 0, |d| {
                                        d.child(
                                            opt_pill(
                                                "midi-opt-lyrics",
                                                format!(
                                                    "Import lyrics (v2+, {selected_lyric_count})"
                                                ),
                                                self.import_lyrics,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_lyrics = !this.import_lyrics;
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(snap != SnapDivision::Off, |d| {
                                        d.child(
                                            opt_pill(
                                                "midi-opt-quantize",
                                                format!("Quantize ({})", snap.label()),
                                                self.quantize_to_snap,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.quantize_to_snap = !this.quantize_to_snap;
                                                cx.notify();
                                            })),
                                        )
                                    }),
                            ),
                    ),
            )
            // === FOOTER ===
            .child(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .bg(theme::c(theme::BG_PANEL))
                    .border_t_1()
                    .border_color(theme::c(theme::BORDER))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if can_import {
                                theme::c(theme::TEXT_SECONDARY)
                            } else {
                                theme::c(theme::TEXT_MUTED)
                            })
                            .child(footer_summary),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                dialog_btn("midi-cancel", "Cancel")
                                    .on_click(|_, window, _| window.remove_window()),
                            )
                            .child(
                                dialog_primary_btn("midi-import-confirm", "Import Notes")
                                    .opacity(if can_import { 1.0 } else { 0.45 })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.perform_import(window, cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn badge(text: impl Into<SharedString>, bg: Rgba, fg: Rgba) -> Div {
    div()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(3.0))
        .bg(bg)
        .border_1()
        .border_color(fg)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(text.into())
}

fn mini_btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(22.0))
        .px(px(7.0))
        .rounded(px(4.0))
        .bg(theme::c(theme::BG_ELEVATED))
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .border_1()
        .border_color(theme::c(theme::BORDER))
        .flex()
        .items_center()
        .text_xs()
        .text_color(theme::c(theme::TEXT_SECONDARY))
        .cursor_pointer()
        .child(label.into())
}

fn opt_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(5.0))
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
        .border_1()
        .border_color(if active {
            theme::c(theme::ACCENT_PRIMARY)
        } else {
            theme::c(theme::BORDER)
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
