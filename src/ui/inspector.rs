use crate::level::{
    IssueSeverity, MAX_DIFFICULTY, MIN_DIFFICULTY, format_timecode, midi_note_name,
};
use crate::projects::replace_project_audio;
use crate::theme;
use crate::ui::store::{EditorStore, StoreEvent};
use crate::ui::text_input::{InputMode, TextInput, TextInputEvent};
use gpui::*;
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum InspectorEvent {
    ImportMidi,
}

pub struct InspectorView {
    store: Entity<EditorStore>,
    title_input: Entity<TextInput>,
    artist_input: Entity<TextInput>,
    id_input: Entity<TextInput>,
    bpm_input: Entity<TextInput>,
    offset_input: Entity<TextInput>,
    note_onset_input: Entity<TextInput>,
    note_offset_input: Entity<TextInput>,
    note_lyric_input: Entity<TextInput>,
    last_selected_uid: Option<u64>,
    tap_times: Vec<Instant>,
    syncing: bool,
}

impl EventEmitter<InspectorEvent> for InspectorView {}

impl InspectorView {
    pub fn new(store: Entity<EditorStore>, cx: &mut Context<Self>) -> Self {
        let title_input = cx.new(|cx| TextInput::new(cx, "Song Title", "", InputMode::Text));
        let artist_input = cx.new(|cx| TextInput::new(cx, "Artist", "", InputMode::Text));
        let id_input = cx.new(|cx| TextInput::new(cx, "level-id", "", InputMode::Text));
        let bpm_input = cx.new(|cx| TextInput::new(cx, "120", "120", InputMode::UnsignedInt));
        let offset_input = cx.new(|cx| TextInput::new(cx, "0", "0", InputMode::SignedInt));
        let note_onset_input = cx.new(|cx| TextInput::new(cx, "0", "", InputMode::UnsignedInt));
        let note_offset_input = cx.new(|cx| TextInput::new(cx, "250", "", InputMode::UnsignedInt));
        let note_lyric_input = cx.new(|cx| {
            TextInput::new(cx, "Syllable / word (Enter → next)", "", InputMode::Text)
        });

        cx.subscribe(&store, |this, _, event, cx| {
            match event {
                StoreEvent::DocumentLoaded
                | StoreEvent::DocumentMutated
                | StoreEvent::NotesImported => {
                    this.sync_from_store(cx);
                }
            }
            cx.notify();
        })
        .detach();

        cx.subscribe(&title_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            if let TextInputEvent::Changed(val) = event {
                this.store.update(cx, |s, cx| {
                    if let Some(doc) = &mut s.document {
                        doc.metadata.title = val.clone();
                        doc.dirty = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();

        cx.subscribe(&artist_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            if let TextInputEvent::Changed(val) = event {
                this.store.update(cx, |s, cx| {
                    if let Some(doc) = &mut s.document {
                        doc.metadata.artist = val.clone();
                        doc.dirty = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();

        cx.subscribe(&id_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            if let TextInputEvent::Changed(val) = event {
                this.store.update(cx, |s, cx| {
                    if let Some(doc) = &mut s.document {
                        doc.metadata.id = val.clone();
                        doc.dirty = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();

        cx.subscribe(&bpm_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            match event {
                TextInputEvent::Changed(val) | TextInputEvent::Submit(val) => {
                    if let Ok(bpm) = val.parse::<i32>()
                        && bpm > 0
                    {
                        this.store.update(cx, |s, cx| {
                            if let Some(doc) = &mut s.document {
                                doc.metadata.bpm = bpm.clamp(1, 999);
                                doc.dirty = true;
                                s.sync_audio_chart();
                                cx.notify();
                            }
                        });
                    }
                }
            }
        })
        .detach();

        cx.subscribe(&offset_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            match event {
                TextInputEvent::Changed(val) | TextInputEvent::Submit(val) => {
                    if let Ok(offset) = val.parse::<i32>() {
                        this.store.update(cx, |s, cx| {
                            if let Some(doc) = &mut s.document {
                                doc.metadata.audio_offset_ms = offset;
                                doc.dirty = true;
                                s.sync_audio_chart();
                                cx.notify();
                            }
                        });
                    }
                }
            }
        })
        .detach();

        cx.subscribe(&note_onset_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            if let TextInputEvent::Submit(val) | TextInputEvent::Changed(val) = event
                && let Ok(onset) = val.parse::<i32>()
            {
                this.update_single_selected_note_timing(Some(onset.max(0)), None, cx);
            }
        })
        .detach();

        cx.subscribe(&note_offset_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            if let TextInputEvent::Submit(val) | TextInputEvent::Changed(val) = event
                && let Ok(offset) = val.parse::<i32>()
            {
                this.update_single_selected_note_timing(None, Some(offset), cx);
            }
        })
        .detach();

        cx.subscribe(&note_lyric_input, |this, _, event, cx| {
            if this.syncing {
                return;
            }
            match event {
                TextInputEvent::Changed(val) => {
                    let cleaned = val.replace(['\r', '\n'], " ");
                    let lyric = if cleaned.trim().is_empty() {
                        None
                    } else {
                        Some(cleaned)
                    };
                    this.store.update(cx, |s, cx| {
                        if s.selected_notes.len() != 1 {
                            return;
                        }
                        let uid = *s.selected_notes.iter().next().unwrap();
                        let Some(doc) = &mut s.document else {
                            return;
                        };
                        let mut upgraded = false;
                        if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid)
                            && note.lyric != lyric
                        {
                            note.lyric = lyric;
                            doc.dirty = true;
                            if note.lyric.is_some() && doc.metadata.format_version < 2 {
                                doc.metadata.format_version = 2;
                                upgraded = true;
                            }
                        }
                        if upgraded {
                            s.set_status("Upgraded level format to v2 for lyrics", false, cx);
                        } else {
                            cx.notify();
                        }
                    });
                }
                TextInputEvent::Submit(_) => {
                    this.store.update(cx, |s, cx| s.select_next_note(cx));
                    this.sync_from_store(cx);
                }
            }
        })
        .detach();

        let mut view = Self {
            store,
            title_input,
            artist_input,
            id_input,
            bpm_input,
            offset_input,
            note_onset_input,
            note_offset_input,
            note_lyric_input,
            last_selected_uid: None,
            tap_times: Vec::new(),
            syncing: false,
        };
        view.sync_from_store(cx);
        view
    }

    pub fn any_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.title_input.read(cx).is_focused(window)
            || self.artist_input.read(cx).is_focused(window)
            || self.id_input.read(cx).is_focused(window)
            || self.bpm_input.read(cx).is_focused(window)
            || self.offset_input.read(cx).is_focused(window)
            || self.note_onset_input.read(cx).is_focused(window)
            || self.note_offset_input.read(cx).is_focused(window)
            || self.note_lyric_input.read(cx).is_focused(window)
    }

    fn update_single_selected_note_timing(
        &mut self,
        new_onset: Option<i32>,
        new_offset: Option<i32>,
        cx: &mut Context<Self>,
    ) {
        self.store.update(cx, |s, cx| {
            if s.selected_notes.len() != 1 {
                return;
            }
            let uid = *s.selected_notes.iter().next().unwrap();
            let Some(doc) = &mut s.document else {
                return;
            };
            if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid) {
                let target_onset = new_onset.unwrap_or(note.onset_ms).max(0);
                let target_offset = new_offset.unwrap_or(note.offset_ms);
                if target_offset > target_onset {
                    note.onset_ms = target_onset;
                    note.offset_ms = target_offset;
                    doc.dirty = true;
                    s.sync_audio_chart();
                    cx.notify();
                }
            }
        });
    }

    pub fn sync_from_store(&mut self, cx: &mut Context<Self>) {
        self.syncing = true;
        let (meta_opt, single_note) = {
            let store = self.store.read(cx);
            let meta = store.document.as_ref().map(|d| d.metadata.clone());
            let single = if store.selected_notes.len() == 1 {
                let uid = *store.selected_notes.iter().next().unwrap();
                store
                    .document
                    .as_ref()
                    .and_then(|d| d.notes.iter().find(|n| n.uid == uid).cloned())
            } else {
                None
            };
            (meta, single)
        };

        if let Some(meta) = meta_opt {
            self.title_input.update(cx, |i, cx| i.set_value(meta.title, cx));
            self.artist_input.update(cx, |i, cx| i.set_value(meta.artist, cx));
            self.id_input.update(cx, |i, cx| i.set_value(meta.id, cx));
            if self.bpm_input.read(cx).value().parse::<i32>().ok() != Some(meta.bpm) {
                self.bpm_input
                    .update(cx, |i, cx| i.set_value(meta.bpm.to_string(), cx));
            }
            if self.offset_input.read(cx).value().parse::<i32>().ok() != Some(meta.audio_offset_ms) {
                self.offset_input
                    .update(cx, |i, cx| i.set_value(meta.audio_offset_ms.to_string(), cx));
            }
        }

        if let Some(note) = single_note {
            let uid_changed = self.last_selected_uid != Some(note.uid);
            self.last_selected_uid = Some(note.uid);
            if uid_changed
                || self.note_onset_input.read(cx).value().parse::<i32>().ok() != Some(note.onset_ms)
            {
                self.note_onset_input
                    .update(cx, |i, cx| i.set_value(note.onset_ms.to_string(), cx));
            }
            if uid_changed
                || self.note_offset_input.read(cx).value().parse::<i32>().ok()
                    != Some(note.offset_ms)
            {
                self.note_offset_input
                    .update(cx, |i, cx| i.set_value(note.offset_ms.to_string(), cx));
            }
            let lyric_str = note.lyric.clone().unwrap_or_default();
            if uid_changed || self.note_lyric_input.read(cx).value() != lyric_str {
                self.note_lyric_input
                    .update(cx, |i, cx| i.set_value(lyric_str, cx));
            }
        } else {
            self.last_selected_uid = None;
        }
        self.syncing = false;
    }

    fn adjust_bpm(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            if let Some(doc) = &mut s.document {
                doc.push_undo();
                doc.metadata.bpm = (doc.metadata.bpm + delta).clamp(20, 400);
                doc.dirty = true;
                s.sync_audio_chart();
                cx.emit(StoreEvent::DocumentMutated);
                cx.notify();
            }
        });
    }

    fn tap_tempo(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(last) = self.tap_times.last()
            && now.duration_since(*last).as_secs_f64() > 2.5
        {
            self.tap_times.clear();
        }
        self.tap_times.push(now);
        if self.tap_times.len() > 8 {
            self.tap_times.remove(0);
        }
        if self.tap_times.len() >= 2 {
            let total = self
                .tap_times
                .last()
                .unwrap()
                .duration_since(*self.tap_times.first().unwrap())
                .as_secs_f64();
            let avg_interval = total / (self.tap_times.len() - 1) as f64;
            if avg_interval > 0.05 {
                let bpm = (60.0 / avg_interval).round().clamp(20.0, 400.0) as i32;
                self.store.update(cx, |s, cx| {
                    if let Some(doc) = &mut s.document {
                        doc.metadata.bpm = bpm;
                        doc.dirty = true;
                        s.sync_audio_chart();
                        cx.emit(StoreEvent::DocumentMutated);
                        cx.notify();
                    }
                });
            }
        }
    }

    fn adjust_offset(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            if let Some(doc) = &mut s.document {
                doc.push_undo();
                doc.metadata.audio_offset_ms += delta;
                doc.dirty = true;
                s.sync_audio_chart();
                cx.emit(StoreEvent::DocumentMutated);
                cx.notify();
            }
        });
    }

    fn pick_replacement_audio(&mut self, cx: &mut Context<Self>) {
        let Some(level_dir) = self
            .store
            .read(cx)
            .document
            .as_ref()
            .map(|d| d.level_dir.clone())
        else {
            return;
        };

        let task = cx.background_executor().spawn(async move {
            rfd::FileDialog::new()
                .set_title("Choose Level Audio File")
                .add_filter("Audio Files", &["ogg", "wav", "mp3", "flac", "m4a"])
                .set_directory(&level_dir)
                .pick_file()
        });

        cx.spawn(async move |this, cx| {
            let picked = task.await;
            if let Some(src_path) = picked {
                let _ = this.update(cx, |this, cx| {
                    this.store.update(cx, |s, cx| {
                        let Some(doc) = &mut s.document else {
                            return;
                        };
                        match replace_project_audio(&doc.level_dir, &src_path) {
                            Ok(rel) => {
                                doc.push_undo();
                                doc.metadata.audio_file = rel;
                                doc.dirty = true;
                                s.reload_audio_from_doc(cx);
                                s.set_status("Updated level audio file", false, cx);
                                cx.emit(StoreEvent::DocumentMutated);
                            }
                            Err(err) => {
                                s.set_status(format!("Audio import failed: {err}"), true, cx);
                            }
                        }
                    });
                });
            }
        })
        .detach();
    }
}

impl Render for InspectorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let Some(doc) = &store.document else {
            return div().into_any_element();
        };

        let issues = store.validation_issues();
        let format_version = doc.metadata.format_version;
        let difficulty = doc.metadata.difficulty;
        let audio_file = doc.metadata.audio_file.clone();
        let decoded = store.decoded_audio.clone();
        let audio_err = store.audio_load_error.clone();
        let audio_loading = store.audio_loading;
        let selected_notes_vec: Vec<_> = doc
            .notes
            .iter()
            .filter(|n| store.selected_notes.contains(&n.uid))
            .cloned()
            .collect();
        let note_count = doc.notes.len();

        div()
            .id("inspector-panel")
            .w(px(310.0))
            .h_full()
            .bg(theme::c(theme::BG_PANEL))
            .border_l_1()
            .border_color(theme::c(theme::BORDER))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .p(px(14.0))
            .gap(px(14.0))
            // === METADATA ===
            .child(
                section_card("Level Metadata")
                    .child(field_row("Title", self.title_input.clone()))
                    .child(field_row("Artist", self.artist_input.clone()))
                    .child(field_row("ID", self.id_input.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(label_text("Format Version"))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.0))
                                    .child(
                                        small_btn("fmt-v1", "v1")
                                            .h(px(24.0))
                                            .bg(if format_version == 1 {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BG_PANEL)
                                            })
                                            .text_color(if format_version == 1 {
                                                rgb(0xffffff)
                                            } else {
                                                theme::c(theme::TEXT_SECONDARY)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.store
                                                    .update(cx, |s, cx| s.set_format_version(1, cx));
                                            })),
                                    )
                                    .child(
                                        small_btn("fmt-v2", "v2")
                                            .h(px(24.0))
                                            .bg(if format_version == 2 {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BG_PANEL)
                                            })
                                            .text_color(if format_version == 2 {
                                                rgb(0xffffff)
                                            } else {
                                                theme::c(theme::TEXT_SECONDARY)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.store
                                                    .update(cx, |s, cx| s.set_format_version(2, cx));
                                            })),
                                    )
                                    .child(
                                        small_btn("fmt-v3", "v3")
                                            .h(px(24.0))
                                            .bg(if format_version == 3 {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BG_PANEL)
                                            })
                                            .text_color(if format_version == 3 {
                                                rgb(0xffffff)
                                            } else {
                                                theme::c(theme::TEXT_SECONDARY)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.store
                                                    .update(cx, |s, cx| s.set_format_version(3, cx));
                                            })),
                                    ),
                            ),
                    )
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
                                    .justify_between()
                                    .child(label_text("Difficulty (v3)"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if difficulty.is_some() {
                                                theme::c(theme::TEXT_PRIMARY)
                                            } else {
                                                theme::c(theme::TEXT_MUTED)
                                            })
                                            .child(match difficulty {
                                                Some(d) => format!("{d} / {MAX_DIFFICULTY}"),
                                                None => "Unset".to_string(),
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id("diff-none")
                                            .flex_1()
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .bg(if difficulty.is_none() {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BG_PANEL)
                                            })
                                            .hover(|s| {
                                                if difficulty.is_none() {
                                                    s
                                                } else {
                                                    s.bg(theme::c(theme::BG_ELEVATED_HOVER))
                                                }
                                            })
                                            .border_1()
                                            .border_color(if difficulty.is_none() {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BORDER)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(if difficulty.is_none() {
                                                rgb(0xffffff)
                                            } else {
                                                theme::c(theme::TEXT_SECONDARY)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.store
                                                    .update(cx, |s, cx| s.set_difficulty(None, cx));
                                            }))
                                            .child("—"),
                                    )
                                    .children((MIN_DIFFICULTY..=MAX_DIFFICULTY).map(|n| {
                                        let active = difficulty == Some(n);
                                        div()
                                            .id(("diff-val", n as usize))
                                            .flex_1()
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .bg(if active {
                                                theme::c(theme::ACCENT_PRIMARY)
                                            } else {
                                                theme::c(theme::BG_PANEL)
                                            })
                                            .hover(|s| {
                                                if active {
                                                    s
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
                                            .justify_center()
                                            .text_xs()
                                            .text_color(if active {
                                                rgb(0xffffff)
                                            } else {
                                                theme::c(theme::TEXT_SECONDARY)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.store.update(cx, |s, cx| {
                                                    s.set_difficulty(Some(n), cx)
                                                });
                                            }))
                                            .child(n.to_string())
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(label_text("BPM"))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().child(self.bpm_input.clone()))
                                    .child(small_btn("bpm-dec", "-1").on_click(cx.listener(
                                        |this, _, _, cx| this.adjust_bpm(-1, cx),
                                    )))
                                    .child(small_btn("bpm-inc", "+1").on_click(cx.listener(
                                        |this, _, _, cx| this.adjust_bpm(1, cx),
                                    )))
                                    .child(
                                        small_btn("bpm-tap", "Tap")
                                            .bg(theme::c(theme::ACCENT_PRIMARY))
                                            .text_color(rgb(0xffffff))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.tap_tempo(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(label_text("Audio Offset (ms)"))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(div().flex_1().child(self.offset_input.clone()))
                                    .child(small_btn("off-m10", "-10").on_click(cx.listener(
                                        |this, _, _, cx| this.adjust_offset(-10, cx),
                                    )))
                                    .child(small_btn("off-m1", "-1").on_click(cx.listener(
                                        |this, _, _, cx| this.adjust_offset(-1, cx),
                                    )))
                                    .child(small_btn("off-p1", "+1").on_click(cx.listener(
                                        |this, _, _, cx| this.adjust_offset(1, cx),
                                    )))
                                    .child(small_btn("off-p10", "+10").on_click(cx.listener(
                                        |this, _, _, cx| this.adjust_offset(10, cx),
                                    ))),
                            ),
                    ),
            )
            // === AUDIO ===
            .child(
                section_card("Audio Track")
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(5.0))
                            .bg(theme::c(theme::BG_INPUT))
                            .border_1()
                            .border_color(theme::c(theme::BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(theme::TEXT_PRIMARY))
                                    .child(audio_file),
                            )
                            .child(if audio_loading {
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::ACCENT_WAVEFORM))
                                    .child("Decoding audio...")
                            } else if let Some(audio) = &decoded {
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::SUCCESS))
                                    .child(format!(
                                        "{} Hz · {}",
                                        audio.sample_rate,
                                        format_timecode(audio.duration_ms as f64)
                                    ))
                            } else if let Some(err) = &audio_err {
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::DANGER))
                                    .child(err.clone())
                            } else {
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child("No audio decoded")
                            }),
                    )
                    .child(
                        small_btn("replace-audio", "Replace / Import Audio...")
                            .w_full()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_replacement_audio(cx);
                            })),
                    ),
            )
            // === MIDI IMPORT ===
            .child(
                section_card("MIDI Import")
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_MUTED))
                            .child("Import note charts and lyrics from a .mid file"),
                    )
                    .child(
                        small_btn("import-midi", "Import MIDI Notes...")
                            .w_full()
                            .justify_center()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(InspectorEvent::ImportMidi);
                            })),
                    ),
            )
            // === SELECTION ===
            .child(if selected_notes_vec.len() == 1 {
                let note = &selected_notes_vec[0];
                let dur = note.offset_ms - note.onset_ms;
                section_card("Selected Note")
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(theme::ACCENT_NOTE_SELECTED))
                                    .child(format!("{} · MIDI {}", midi_note_name(note.pitch), note.pitch)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(theme::TEXT_MUTED))
                                    .child(format!("{dur} ms")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(small_btn("tr-m12", "-12").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(-12, cx));
                                }),
                            ))
                            .child(small_btn("tr-m1", "-1").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(-1, cx));
                                }),
                            ))
                            .child(small_btn("tr-p1", "+1").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(1, cx));
                                }),
                            ))
                            .child(small_btn("tr-p12", "+12").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(12, cx));
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .child(div().flex_1().child(field_row("Onset (ms)", self.note_onset_input.clone())))
                            .child(div().flex_1().child(field_row("Offset (ms)", self.note_offset_input.clone()))),
                    )
                    .child(field_row("Lyric (v2+)", self.note_lyric_input.clone()))
                    .child(
                        small_btn("del-note", "Delete Note")
                            .w_full()
                            .justify_center()
                            .text_color(theme::c(theme::DANGER))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |s, cx| s.delete_selected(cx));
                            })),
                    )
            } else if selected_notes_vec.len() > 1 {
                section_card("Selection")
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::ACCENT_NOTE_SELECTED))
                            .child(format!("{} notes selected", selected_notes_vec.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(small_btn("mtr-m12", "-12").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(-12, cx));
                                }),
                            ))
                            .child(small_btn("mtr-m1", "-1").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(-1, cx));
                                }),
                            ))
                            .child(small_btn("mtr-p1", "+1").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(1, cx));
                                }),
                            ))
                            .child(small_btn("mtr-p12", "+12").flex_1().justify_center().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.transpose_selected(12, cx));
                                }),
                            )),
                    )
                    .child(
                        small_btn("quantize-sel", "Quantize Onsets to Grid")
                            .w_full()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |s, cx| s.quantize_selected(cx));
                            })),
                    )
                    .child(
                        small_btn("clear-lyrics-sel", "Clear Lyrics")
                            .w_full()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |s, cx| s.clear_selected_lyrics(cx));
                            })),
                    )
                    .child(
                        small_btn("del-sel", "Delete Selected")
                            .w_full()
                            .justify_center()
                            .text_color(theme::c(theme::DANGER))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |s, cx| s.delete_selected(cx));
                            })),
                    )
            } else {
                section_card("Chart Summary")
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_SECONDARY))
                            .child(format!("Total notes: {note_count}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(theme::TEXT_MUTED))
                            .child("Click + drag grid to draw notes. Drag note edges to resize. Right-click deletes. Hold Alt to disable snap. Ctrl+Wheel zooms."),
                    )
            })
            // === VALIDATION ===
            .child(
                section_card("Level Validation")
                    .child(if issues.is_empty() {
                        div()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(5.0))
                            .bg(theme::ca(0x22c55e1e))
                            .border_1()
                            .border_color(theme::ca(0x22c55e55))
                            .text_xs()
                            .text_color(theme::c(theme::SUCCESS))
                            .child(format!(
                                "Valid for SMTGame (formatVersion {format_version})"
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .children(issues.into_iter().map(|issue| {
                                let (bg, border, fg, prefix) = match issue.severity {
                                    IssueSeverity::Error => (
                                        theme::ca(0xef44441f),
                                        theme::ca(0xef444455),
                                        theme::c(theme::DANGER),
                                        "Error: ",
                                    ),
                                    IssueSeverity::Warning => (
                                        theme::ca(0xf59e0b1f),
                                        theme::ca(0xf59e0b55),
                                        theme::c(theme::WARNING),
                                        "Warn: ",
                                    ),
                                };
                                div()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(4.0))
                                    .bg(bg)
                                    .border_1()
                                    .border_color(border)
                                    .text_xs()
                                    .text_color(fg)
                                    .child(format!("{prefix}{}", issue.message))
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }
}

fn section_card(title: &'static str) -> Div {
    div()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme::c(theme::BG_ELEVATED))
        .border_1()
        .border_color(theme::c(theme::BORDER_SUBTLE))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::c(theme::TEXT_SECONDARY))
                .child(title),
        )
}

fn label_text(text: &'static str) -> Div {
    div()
        .text_xs()
        .text_color(theme::c(theme::TEXT_MUTED))
        .child(text)
}

fn field_row(label: &'static str, input: Entity<TextInput>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(label_text(label))
        .child(input)
}

fn small_btn(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .bg(theme::c(theme::BG_PANEL))
        .hover(|s| s.bg(theme::c(theme::BG_ELEVATED_HOVER)))
        .border_1()
        .border_color(theme::c(theme::BORDER))
        .flex()
        .items_center()
        .text_xs()
        .text_color(theme::c(theme::TEXT_PRIMARY))
        .cursor_pointer()
        .child(label)
}
