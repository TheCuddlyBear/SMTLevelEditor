use crate::level::{
    EditorNote, SnapDivision, beat_ms, default_note_duration_ms, format_timecode, is_black_key,
    midi_note_name, snap_chart_ms, snap_step_ms,
};
use crate::theme;
use crate::ui::store::{EditorStore, EditorTool, StoreEvent};
use gpui::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

const PIANO_WIDTH: f32 = 64.0;
const RULER_HEIGHT: f32 = 30.0;
const WAVEFORM_HEIGHT: f32 = 44.0;
const LYRICS_HEIGHT: f32 = 30.0;
const EDGE_RESIZE_PX: f32 = 7.0;
const MIN_NOTE_MS: i32 = 20;

#[derive(Debug, Clone)]
enum DragState {
    None,
    ScrubRuler,
    AuditionPiano {
        last_pitch: i32,
    },
    Pan {
        start_pos: Point<Pixels>,
        orig_scroll_ms: f64,
        orig_top_pitch: f32,
    },
    CreateNote {
        uid: u64,
        anchor_chart_ms: i32,
        pitch: i32,
        moved: bool,
    },
    MoveNotes {
        start_chart_ms: f64,
        start_pitch: i32,
        initial: Vec<(u64, i32, i32, i32)>,
        last_pitch_delta: i32,
        undo_pushed: bool,
    },
    ResizeStart {
        uid: u64,
        fixed_offset: i32,
        undo_pushed: bool,
    },
    ResizeEnd {
        uid: u64,
        fixed_onset: i32,
        undo_pushed: bool,
    },
    Marquee {
        start_pos: Point<f32>,
        current_pos: Point<f32>,
        additive: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitPart {
    StartEdge,
    EndEdge,
    Body,
}

struct HitNote {
    uid: u64,
    part: HitPart,
}

pub struct PianoRollView {
    store: Entity<EditorStore>,
    scroll_ms: f64,
    px_per_ms: f64,
    top_pitch: f32,
    row_height: f32,
    drag: DragState,
    hover_pitch: Option<i32>,
    last_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl PianoRollView {
    pub fn new(store: Entity<EditorStore>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&store, |this, _store, event, cx| {
            if matches!(event, StoreEvent::DocumentLoaded | StoreEvent::NotesImported) {
                this.center_on_content(false, cx);
            }
            cx.notify();
        })
        .detach();

        Self {
            store,
            scroll_ms: 0.0,
            px_per_ms: 0.12,
            top_pitch: 78.0,
            row_height: 20.0,
            drag: DragState::None,
            hover_pitch: None,
            last_bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }

    pub fn zoom_horizontal(&mut self, factor: f64, anchor_x: Option<f32>, cx: &mut Context<Self>) {
        let bounds = self.last_bounds.get();
        let grid_w = (f32::from(bounds.size.width) - PIANO_WIDTH).max(200.0);
        let rel_x = anchor_x
            .map(|x| (x - PIANO_WIDTH).clamp(0.0, grid_w))
            .unwrap_or(grid_w * 0.35);

        let anchor_ms = self.scroll_ms + (rel_x as f64) / self.px_per_ms;
        let new_px = (self.px_per_ms * factor).clamp(0.015, 1.2);
        self.px_per_ms = new_px;
        self.scroll_ms = (anchor_ms - (rel_x as f64) / self.px_per_ms).max(-2000.0);
        cx.notify();
    }

    pub fn center_on_content(&mut self, fit_time: bool, cx: &mut Context<Self>) {
        let bounds = self.last_bounds.get();
        let show_wave = self.store.read(cx).show_waveform;
        let header_h = RULER_HEIGHT + if show_wave { WAVEFORM_HEIGHT } else { 0.0 };
        let grid_h = (f32::from(bounds.size.height) - header_h - LYRICS_HEIGHT).max(320.0);
        let visible_rows = grid_h / self.row_height;

        let (median_pitch, min_song_ms, max_song_ms) = {
            let store = self.store.read(cx);
            if let Some(doc) = &store.document {
                let mut pitches: Vec<i32> = doc.notes.iter().map(|n| n.pitch).collect();
                let median = if pitches.is_empty() {
                    64.0
                } else {
                    pitches.sort_unstable();
                    pitches[pitches.len() / 2] as f32
                };
                let offset = doc.metadata.audio_offset_ms as f64;
                let chart_min = doc
                    .notes
                    .iter()
                    .map(|n| n.onset_ms as f64 + offset)
                    .fold(f64::INFINITY, f64::min);
                let chart_max = doc
                    .notes
                    .iter()
                    .map(|n| n.offset_ms as f64 + offset)
                    .fold(0.0f64, f64::max);
                let song_dur = store
                    .decoded_audio
                    .as_ref()
                    .map(|a| a.duration_ms as f64)
                    .unwrap_or(0.0);
                let end = chart_max.max(song_dur).max(4000.0);
                let start = if chart_min.is_finite() {
                    chart_min.min(0.0)
                } else {
                    0.0
                };
                (median, start, end)
            } else {
                (64.0, 0.0, 10_000.0)
            }
        };

        self.top_pitch = (median_pitch + visible_rows * 0.5).clamp(visible_rows - 1.0, 127.5);
        if fit_time {
            let grid_w = (f32::from(bounds.size.width) - PIANO_WIDTH).max(400.0) as f64;
            let span = (max_song_ms - min_song_ms).max(2000.0);
            self.px_per_ms = ((grid_w * 0.92) / span).clamp(0.015, 1.2);
            self.scroll_ms = (min_song_ms - 250.0).max(-1000.0);
        } else {
            self.scroll_ms = 0.0;
        }
        cx.notify();
    }

    fn header_height(&self, cx: &App) -> f32 {
        RULER_HEIGHT + if self.store.read(cx).show_waveform { WAVEFORM_HEIGHT } else { 0.0 }
    }

    fn song_ms_to_x(&self, song_ms: f64, grid_left: f32) -> f32 {
        grid_left + ((song_ms - self.scroll_ms) * self.px_per_ms) as f32
    }

    fn x_to_song_ms(&self, x: f32, grid_left: f32) -> f64 {
        self.scroll_ms + ((x - grid_left) as f64) / self.px_per_ms
    }

    fn pitch_to_top_y(&self, pitch: i32, grid_top: f32) -> f32 {
        grid_top + (self.top_pitch - pitch as f32) * self.row_height
    }

    fn y_to_pitch(&self, y: f32, grid_top: f32) -> i32 {
        let p = (self.top_pitch - ((y - grid_top) / self.row_height)).ceil() as i32;
        p.clamp(0, 127)
    }

    fn clamp_scroll(&mut self, grid_h: f32) {
        let visible_rows = (grid_h / self.row_height).max(1.0);
        let min_top = (visible_rows - 1.0).min(127.0);
        self.top_pitch = self.top_pitch.clamp(min_top, 127.5);
        self.scroll_ms = self.scroll_ms.max(-2000.0);
    }

    fn hit_test_note(
        &self,
        local_pos: Point<f32>,
        grid_left: f32,
        grid_top: f32,
        notes: &[EditorNote],
        audio_offset_ms: i32,
    ) -> Option<HitNote> {
        for note in notes.iter().rev() {
            let x1 = self.song_ms_to_x((note.onset_ms + audio_offset_ms) as f64, grid_left);
            let x2 = self.song_ms_to_x((note.offset_ms + audio_offset_ms) as f64, grid_left);
            let y1 = self.pitch_to_top_y(note.pitch, grid_top);
            let y2 = y1 + self.row_height;

            if local_pos.y >= y1 && local_pos.y <= y2 && local_pos.x >= x1 - 2.0 && local_pos.x <= x2 + 2.0 {
                let width = x2 - x1;
                let edge = (EDGE_RESIZE_PX).min(width * 0.28);
                let part = if local_pos.x <= x1 + edge {
                    HitPart::StartEdge
                } else if local_pos.x >= x2 - edge {
                    HitPart::EndEdge
                } else {
                    HitPart::Body
                };
                return Some(HitNote {
                    uid: note.uid,
                    part,
                });
            }
        }
        None
    }

    fn local_pos(&self, window_pos: Point<Pixels>) -> Point<f32> {
        let b = self.last_bounds.get();
        point(
            f32::from(window_pos.x - b.origin.x),
            f32::from(window_pos.y - b.origin.y),
        )
    }

    fn maybe_follow_playhead(&mut self, cx: &App) {
        let store = self.store.read(cx);
        if !store.follow_playhead || !store.audio.is_playing() {
            return;
        }
        let bounds = self.last_bounds.get();
        let grid_w = (f32::from(bounds.size.width) - PIANO_WIDTH).max(100.0) as f64;
        let visible_ms = grid_w / self.px_per_ms;
        let pos_ms = store.audio.position_ms();
        if pos_ms > self.scroll_ms + visible_ms * 0.88 || pos_ms < self.scroll_ms {
            self.scroll_ms = (pos_ms - visible_ms * 0.15).max(-500.0);
        }
    }

    fn snap_for_event(&self, alt_held: bool, chart_ms: f64, bpm: i32, snap: SnapDivision) -> i32 {
        if alt_held {
            chart_ms.round().max(0.0) as i32
        } else {
            snap_chart_ms(chart_ms, bpm, snap)
        }
    }

    fn on_mouse_down_left(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.blur(cx);
        let pos = self.local_pos(event.position);
        let header_h = self.header_height(cx);
        let grid_left = PIANO_WIDTH;
        let grid_top = header_h;
        let total_h = f32::from(self.last_bounds.get().size.height);
        let grid_bottom = (total_h - LYRICS_HEIGHT).max(grid_top);

        // 1. Ruler click -> scrub playhead
        if pos.x >= grid_left && pos.y < RULER_HEIGHT {
            let song_ms = self.x_to_song_ms(pos.x, grid_left).max(0.0);
            self.store.read(cx).audio.seek_ms(song_ms);
            self.drag = DragState::ScrubRuler;
            cx.notify();
            return;
        }

        // 2. Waveform strip click -> seek playhead
        if pos.x >= grid_left && pos.y >= RULER_HEIGHT && pos.y < header_h {
            let song_ms = self.x_to_song_ms(pos.x, grid_left).max(0.0);
            self.store.read(cx).audio.seek_ms(song_ms);
            self.drag = DragState::ScrubRuler;
            cx.notify();
            return;
        }

        // 3. Lyrics lane click -> select lyric note (or seek playhead)
        if pos.x >= grid_left && pos.y >= grid_bottom {
            let shift = event.modifiers.shift;
            let hit_lyric_uid = {
                let store = self.store.read(cx);
                store.document.as_ref().and_then(|doc| {
                    let offset = doc.metadata.audio_offset_ms as f64;
                    doc.notes.iter().rev().find_map(|note| {
                        let lyric = note.lyric.as_deref()?;
                        let x1 = self.song_ms_to_x(note.onset_ms as f64 + offset, grid_left);
                        let x2 = self.song_ms_to_x(note.offset_ms as f64 + offset, grid_left);
                        let est_w = lyric.chars().count() as f32 * 7.2 + 10.0;
                        let hit_end = x2.max(x1 + est_w);
                        if pos.x >= x1 - 2.0 && pos.x <= hit_end {
                            Some((note.uid, note.pitch))
                        } else {
                            None
                        }
                    })
                })
            };

            if let Some((uid, pitch)) = hit_lyric_uid {
                self.store.update(cx, |s, cx| {
                    if shift {
                        if s.selected_notes.contains(&uid) {
                            s.selected_notes.remove(&uid);
                        } else {
                            s.selected_notes.insert(uid);
                        }
                    } else {
                        s.selected_notes.clear();
                        s.selected_notes.insert(uid);
                    }
                    s.audio.trigger_preview(pitch);
                    cx.emit(StoreEvent::DocumentMutated);
                    cx.notify();
                });
            } else {
                let song_ms = self.x_to_song_ms(pos.x, grid_left).max(0.0);
                self.store.read(cx).audio.seek_ms(song_ms);
                self.drag = DragState::ScrubRuler;
                cx.notify();
            }
            return;
        }

        // 4. Piano gutter click -> audition pitch
        if pos.x < grid_left && pos.y >= grid_top && pos.y < grid_bottom {
            let pitch = self.y_to_pitch(pos.y, grid_top);
            self.store.update(cx, |s, cx| {
                s.preview_pitch = Some(pitch);
                s.audio.trigger_preview_always(pitch);
                cx.notify();
            });
            self.drag = DragState::AuditionPiano { last_pitch: pitch };
            return;
        }

        if pos.x < grid_left || pos.y < grid_top || pos.y >= grid_bottom {
            return;
        }

        let shift = event.modifiers.shift;
        let alt = event.modifiers.alt;

        let (hit, bpm, offset_ms, tool, snap) = {
            let store = self.store.read(cx);
            let Some(doc) = &store.document else {
                return;
            };
            let hit = self.hit_test_note(
                pos,
                grid_left,
                grid_top,
                &doc.notes,
                doc.metadata.audio_offset_ms,
            );
            (
                hit,
                doc.metadata.bpm,
                doc.metadata.audio_offset_ms,
                store.tool,
                store.snap,
            )
        };

        if let Some(hit) = hit {
            let note_info = self.store.update(cx, |store, cx| {
                let Some(doc) = &mut store.document else {
                    return None;
                };
                let note = doc.notes.iter().find(|n| n.uid == hit.uid)?.clone();
                if shift {
                    if store.selected_notes.contains(&hit.uid) {
                        store.selected_notes.remove(&hit.uid);
                    } else {
                        store.selected_notes.insert(hit.uid);
                    }
                } else if !store.selected_notes.contains(&hit.uid) {
                    store.selected_notes.clear();
                    store.selected_notes.insert(hit.uid);
                }
                store.audio.trigger_preview(note.pitch);
                let initial: Vec<(u64, i32, i32, i32)> = doc
                    .notes
                    .iter()
                    .filter(|n| store.selected_notes.contains(&n.uid))
                    .map(|n| (n.uid, n.onset_ms, n.offset_ms, n.pitch))
                    .collect();
                cx.notify();
                Some((note, initial))
            });

            if let Some((note, initial)) = note_info {
                let chart_ms = self.x_to_song_ms(pos.x, grid_left) - offset_ms as f64;
                let click_pitch = self.y_to_pitch(pos.y, grid_top);
                self.drag = match hit.part {
                    HitPart::StartEdge => DragState::ResizeStart {
                        uid: note.uid,
                        fixed_offset: note.offset_ms,
                        undo_pushed: false,
                    },
                    HitPart::EndEdge => DragState::ResizeEnd {
                        uid: note.uid,
                        fixed_onset: note.onset_ms,
                        undo_pushed: false,
                    },
                    HitPart::Body => DragState::MoveNotes {
                        start_chart_ms: chart_ms,
                        start_pitch: click_pitch,
                        initial,
                        last_pitch_delta: 0,
                        undo_pushed: false,
                    },
                };
            }
            return;
        }

        // Empty grid click
        if tool == EditorTool::Select || shift {
            if !shift {
                self.store.update(cx, |s, cx| s.clear_selection(cx));
            }
            self.drag = DragState::Marquee {
                start_pos: pos,
                current_pos: pos,
                additive: shift,
            };
            cx.notify();
            return;
        }

        // Draw mode: create note immediately and allow dragging out its duration
        let pitch = self.y_to_pitch(pos.y, grid_top);
        let raw_chart_ms = self.x_to_song_ms(pos.x, grid_left) - offset_ms as f64;
        let onset = self.snap_for_event(alt, raw_chart_ms, bpm, snap);
        let default_dur = default_note_duration_ms(bpm, snap);

        let uid = self.store.update(cx, |store, cx| {
            let Some(doc) = &mut store.document else {
                return None;
            };
            doc.push_undo();
            let uid = doc.alloc_uid();
            doc.notes.push(EditorNote {
                uid,
                onset_ms: onset,
                offset_ms: onset + default_dur,
                pitch,
                lyric: None,
            });
            doc.dirty = true;
            store.selected_notes.clear();
            store.selected_notes.insert(uid);
            store.audio.trigger_preview(pitch);
            store.sync_audio_chart();
            cx.emit(StoreEvent::DocumentMutated);
            cx.notify();
            Some(uid)
        });

        if let Some(uid) = uid {
            self.drag = DragState::CreateNote {
                uid,
                anchor_chart_ms: onset,
                pitch,
                moved: false,
            };
        }
    }

    fn on_mouse_down_right(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.local_pos(event.position);
        let header_h = self.header_height(cx);
        let grid_bottom = (f32::from(self.last_bounds.get().size.height) - LYRICS_HEIGHT).max(header_h);
        if pos.x < PIANO_WIDTH || pos.y < header_h || pos.y >= grid_bottom {
            return;
        }
        self.store.update(cx, |store, cx| {
            let Some(doc) = &mut store.document else {
                return;
            };
            if let Some(hit) = self.hit_test_note(
                pos,
                PIANO_WIDTH,
                header_h,
                &doc.notes,
                doc.metadata.audio_offset_ms,
            ) {
                doc.push_undo();
                doc.notes.retain(|n| n.uid != hit.uid);
                store.selected_notes.remove(&hit.uid);
                doc.dirty = true;
                store.sync_audio_chart();
                cx.emit(StoreEvent::DocumentMutated);
                cx.notify();
            }
        });
    }

    fn on_mouse_down_middle(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.drag = DragState::Pan {
            start_pos: event.position,
            orig_scroll_ms: self.scroll_ms,
            orig_top_pitch: self.top_pitch,
        };
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.local_pos(event.position);
        let header_h = self.header_height(cx);
        let grid_left = PIANO_WIDTH;
        let grid_top = header_h;
        let grid_bottom = (f32::from(self.last_bounds.get().size.height) - LYRICS_HEIGHT).max(grid_top);

        if pos.y >= grid_top && pos.y < grid_bottom {
            let p = self.y_to_pitch(pos.y, grid_top);
            if self.hover_pitch != Some(p) {
                self.hover_pitch = Some(p);
                cx.notify();
            }
        } else if self.hover_pitch.is_some() {
            self.hover_pitch = None;
            cx.notify();
        }

        let alt = event.modifiers.alt;

        match self.drag.clone() {
            DragState::None => {}
            DragState::ScrubRuler => {
                let song_ms = self.x_to_song_ms(pos.x, grid_left).max(0.0);
                self.store.read(cx).audio.seek_ms(song_ms);
                cx.notify();
            }
            DragState::AuditionPiano { last_pitch } => {
                let pitch = self.y_to_pitch(pos.y, grid_top);
                if pitch != last_pitch {
                    self.drag = DragState::AuditionPiano { last_pitch: pitch };
                    self.store.update(cx, |s, cx| {
                        s.preview_pitch = Some(pitch);
                        s.audio.trigger_preview_always(pitch);
                        cx.notify();
                    });
                }
            }
            DragState::Pan {
                start_pos,
                orig_scroll_ms,
                orig_top_pitch,
            } => {
                let dx = f32::from(event.position.x - start_pos.x) as f64;
                let dy = f32::from(event.position.y - start_pos.y);
                self.scroll_ms = (orig_scroll_ms - dx / self.px_per_ms).max(-2000.0);
                self.top_pitch = orig_top_pitch + dy / self.row_height;
                let bounds = self.last_bounds.get();
                let grid_h = (f32::from(bounds.size.height) - header_h - LYRICS_HEIGHT).max(100.0);
                self.clamp_scroll(grid_h);
                cx.notify();
            }
            DragState::CreateNote {
                uid,
                anchor_chart_ms,
                pitch,
                moved,
            } => {
                let cur_song_ms = self.x_to_song_ms(pos.x, grid_left);
                let new_moved = self.store.update(cx, |store, cx| {
                    let snap = store.snap;
                    let Some(doc) = &mut store.document else {
                        return moved;
                    };
                    let bpm = doc.metadata.bpm;
                    let offset = doc.metadata.audio_offset_ms;
                    let cur_chart_ms = cur_song_ms - offset as f64;
                    let snapped = if alt {
                        cur_chart_ms.round().max(0.0) as i32
                    } else {
                        snap_chart_ms(cur_chart_ms, bpm, snap)
                    };

                    let mut new_moved = moved;
                    if (snapped - anchor_chart_ms).abs() >= MIN_NOTE_MS {
                        new_moved = true;
                    }
                    let (onset, offset_ms) = if new_moved {
                        if snapped >= anchor_chart_ms {
                            (
                                anchor_chart_ms,
                                snapped.max(anchor_chart_ms + MIN_NOTE_MS),
                            )
                        } else {
                            (
                                snapped.max(0),
                                anchor_chart_ms.max(snapped.max(0) + MIN_NOTE_MS),
                            )
                        }
                    } else {
                        (
                            anchor_chart_ms,
                            anchor_chart_ms + default_note_duration_ms(bpm, snap),
                        )
                    };

                    if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid) {
                        note.onset_ms = onset;
                        note.offset_ms = offset_ms;
                        note.pitch = pitch;
                        doc.dirty = true;
                    }
                    store.sync_audio_chart();
                    cx.emit(StoreEvent::DocumentMutated);
                    cx.notify();
                    new_moved
                });
                self.drag = DragState::CreateNote {
                    uid,
                    anchor_chart_ms,
                    pitch,
                    moved: new_moved,
                };
            }
            DragState::MoveNotes {
                start_chart_ms,
                start_pitch,
                initial,
                last_pitch_delta,
                undo_pushed,
            } => {
                let cur_pitch = self.y_to_pitch(pos.y, grid_top);
                let pitch_delta = cur_pitch - start_pitch;

                let new_undo_pushed = self.store.update(cx, |store, cx| {
                    let snap = store.snap;
                    let Some(doc) = &mut store.document else {
                        return undo_pushed;
                    };
                    let bpm = doc.metadata.bpm;
                    let offset = doc.metadata.audio_offset_ms;
                    let cur_chart_ms = self.x_to_song_ms(pos.x, grid_left) - offset as f64;
                    let raw_delta_ms = cur_chart_ms - start_chart_ms;

                    let lead_orig_onset = initial.first().map(|i| i.1).unwrap_or(0);
                    let lead_target_onset = if alt {
                        (lead_orig_onset as f64 + raw_delta_ms).round() as i32
                    } else {
                        snap_chart_ms(lead_orig_onset as f64 + raw_delta_ms, bpm, snap)
                    };
                    let mut delta_ms = lead_target_onset - lead_orig_onset;

                    // Prevent any note in selection from going < 0ms
                    let min_onset = initial.iter().map(|i| i.1).min().unwrap_or(0);
                    if min_onset + delta_ms < 0 {
                        delta_ms = -min_onset;
                    }

                    // Clamp pitch delta to 0..=127 for all notes
                    let min_p = initial.iter().map(|i| i.3).min().unwrap_or(0);
                    let max_p = initial.iter().map(|i| i.3).max().unwrap_or(127);
                    let clamped_pitch_delta = pitch_delta.clamp(-min_p, 127 - max_p);

                    if delta_ms == 0 && clamped_pitch_delta == 0 && !undo_pushed {
                        return false;
                    }

                    let mut pushed = undo_pushed;
                    if !pushed {
                        doc.push_undo();
                        pushed = true;
                    }

                    for (uid, orig_on, orig_off, orig_p) in &initial {
                        if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == *uid) {
                            note.onset_ms = orig_on + delta_ms;
                            note.offset_ms = orig_off + delta_ms;
                            note.pitch = (orig_p + clamped_pitch_delta).clamp(0, 127);
                        }
                    }

                    if clamped_pitch_delta != last_pitch_delta
                        && let Some((_, _, _, orig_p)) = initial.first()
                    {
                        store
                            .audio
                            .trigger_preview((orig_p + clamped_pitch_delta).clamp(0, 127));
                    }

                    doc.dirty = true;
                    store.sync_audio_chart();
                    cx.emit(StoreEvent::DocumentMutated);
                    cx.notify();
                    pushed
                });

                if let DragState::MoveNotes {
                    last_pitch_delta: lpd,
                    undo_pushed: up,
                    ..
                } = &mut self.drag
                {
                    *lpd = pitch_delta;
                    *up = new_undo_pushed;
                }
            }
            DragState::ResizeStart {
                uid,
                fixed_offset,
                undo_pushed,
            } => {
                let pushed = self.store.update(cx, |store, cx| {
                    let snap = store.snap;
                    let Some(doc) = &mut store.document else {
                        return undo_pushed;
                    };
                    let bpm = doc.metadata.bpm;
                    let offset = doc.metadata.audio_offset_ms;
                    let cur_chart_ms = self.x_to_song_ms(pos.x, grid_left) - offset as f64;
                    let snapped = self
                        .snap_for_event(alt, cur_chart_ms, bpm, snap)
                        .min(fixed_offset - MIN_NOTE_MS)
                        .max(0);

                    let mut pushed = undo_pushed;
                    if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid) {
                        if note.onset_ms == snapped && !pushed {
                            return false;
                        }
                        if !pushed {
                            doc.push_undo();
                            pushed = true;
                        }
                        if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid) {
                            note.onset_ms = snapped;
                        }
                        doc.dirty = true;
                        store.sync_audio_chart();
                        cx.emit(StoreEvent::DocumentMutated);
                        cx.notify();
                    }
                    pushed
                });
                if let DragState::ResizeStart {
                    undo_pushed: up, ..
                } = &mut self.drag
                {
                    *up = pushed;
                }
            }
            DragState::ResizeEnd {
                uid,
                fixed_onset,
                undo_pushed,
            } => {
                let pushed = self.store.update(cx, |store, cx| {
                    let snap = store.snap;
                    let Some(doc) = &mut store.document else {
                        return undo_pushed;
                    };
                    let bpm = doc.metadata.bpm;
                    let offset = doc.metadata.audio_offset_ms;
                    let cur_chart_ms = self.x_to_song_ms(pos.x, grid_left) - offset as f64;
                    let snapped = self
                        .snap_for_event(alt, cur_chart_ms, bpm, snap)
                        .max(fixed_onset + MIN_NOTE_MS);

                    let mut pushed = undo_pushed;
                    if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid) {
                        if note.offset_ms == snapped && !pushed {
                            return false;
                        }
                        if !pushed {
                            doc.push_undo();
                            pushed = true;
                        }
                        if let Some(note) = doc.notes.iter_mut().find(|n| n.uid == uid) {
                            note.offset_ms = snapped;
                        }
                        doc.dirty = true;
                        store.sync_audio_chart();
                        cx.emit(StoreEvent::DocumentMutated);
                        cx.notify();
                    }
                    pushed
                });
                if let DragState::ResizeEnd {
                    undo_pushed: up, ..
                } = &mut self.drag
                {
                    *up = pushed;
                }
            }
            DragState::Marquee {
                start_pos,
                additive,
                ..
            } => {
                self.drag = DragState::Marquee {
                    start_pos,
                    current_pos: pos,
                    additive,
                };
                self.apply_marquee_selection(start_pos, pos, additive, grid_left, grid_top, cx);
                cx.notify();
            }
        }
    }

    fn apply_marquee_selection(
        &self,
        a: Point<f32>,
        b: Point<f32>,
        additive: bool,
        grid_left: f32,
        grid_top: f32,
        cx: &mut Context<Self>,
    ) {
        let min_x = a.x.min(b.x);
        let max_x = a.x.max(b.x);
        let min_y = a.y.min(b.y);
        let max_y = a.y.max(b.y);

        self.store.update(cx, |store, cx| {
            let Some(doc) = &store.document else {
                return;
            };
            if !additive {
                store.selected_notes.clear();
            }
            let offset = doc.metadata.audio_offset_ms as f64;
            for note in &doc.notes {
                let nx1 = self.song_ms_to_x(note.onset_ms as f64 + offset, grid_left);
                let nx2 = self.song_ms_to_x(note.offset_ms as f64 + offset, grid_left);
                let ny1 = self.pitch_to_top_y(note.pitch, grid_top);
                let ny2 = ny1 + self.row_height;

                if nx2 >= min_x && nx1 <= max_x && ny2 >= min_y && ny1 <= max_y {
                    store.selected_notes.insert(note.uid);
                }
            }
            cx.notify();
        });
    }

    fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_mutating_drag = matches!(
            self.drag,
            DragState::CreateNote { .. }
                | DragState::MoveNotes {
                    undo_pushed: true,
                    ..
                }
                | DragState::ResizeStart {
                    undo_pushed: true,
                    ..
                }
                | DragState::ResizeEnd {
                    undo_pushed: true,
                    ..
                }
        );

        self.drag = DragState::None;
        self.store.update(cx, |store, cx| {
            store.preview_pitch = None;
            if had_mutating_drag {
                if let Some(doc) = &mut store.document {
                    doc.sort_notes();
                }
                store.sync_audio_chart();
            }
            cx.notify();
        });
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (dx, dy) = match event.delta {
            ScrollDelta::Lines(p) => (p.x * 48.0, p.y * 48.0),
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        };

        let bounds = self.last_bounds.get();
        let header_h = self.header_height(cx);
        let grid_h = (f32::from(bounds.size.height) - header_h - LYRICS_HEIGHT).max(100.0);

        let primary_mod = event.modifiers.control || event.modifiers.platform;
        if primary_mod && event.modifiers.shift {
            let factor = if dy > 0.0 { 1.12 } else { 0.89 };
            self.row_height = (self.row_height * factor).clamp(10.0, 36.0);
            self.clamp_scroll(grid_h);
            cx.notify();
            return;
        }

        if primary_mod {
            let local = self.local_pos(event.position);
            let factor = if dy > 0.0 { 1.18 } else { 0.85 };
            self.zoom_horizontal(factor, Some(local.x), cx);
            return;
        }

        if event.modifiers.shift {
            self.scroll_ms = (self.scroll_ms - (dy as f64) * 2.5 / self.px_per_ms).max(-2000.0);
            cx.notify();
            return;
        }

        if dx.abs() > 0.1 {
            self.scroll_ms = (self.scroll_ms - (dx as f64) * 2.0 / self.px_per_ms).max(-2000.0);
        }
        if dy.abs() > 0.1 {
            self.top_pitch += dy / self.row_height;
            self.clamp_scroll(grid_h);
        }
        cx.notify();
    }
}

impl Render for PianoRollView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.maybe_follow_playhead(cx);

        let store = self.store.read(cx);
        let doc_opt = store.document.clone();
        let decoded_audio = store.decoded_audio.clone();
        let audio_loading = store.audio_loading;
        let selected_notes: HashSet<u64> = store.selected_notes.clone();
        let snap = store.snap;
        let show_waveform = store.show_waveform;
        let playhead_ms = store.audio.position_ms();
        let is_playing = store.audio.is_playing();
        let preview_pitch = store.preview_pitch;

        let scroll_ms = self.scroll_ms;
        let px_per_ms = self.px_per_ms;
        let top_pitch = self.top_pitch;
        let row_height = self.row_height;
        let hover_pitch = self.hover_pitch;
        let marquee = match &self.drag {
            DragState::Marquee {
                start_pos,
                current_pos,
                ..
            } => Some((*start_pos, *current_pos)),
            _ => None,
        };
        let bounds_cell = Rc::clone(&self.last_bounds);

        div()
            .id("piano-roll-surface")
            .size_full()
            .bg(theme::c(theme::BG_CANVAS))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down_left))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down_right))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down_middle))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        bounds_cell.set(bounds);
                    },
                    move |bounds, _, window, cx| {
                        let ox = f32::from(bounds.origin.x);
                        let oy = f32::from(bounds.origin.y);
                        let total_w = f32::from(bounds.size.width);
                        let total_h = f32::from(bounds.size.height);
                        if total_w <= PIANO_WIDTH + 10.0 || total_h <= RULER_HEIGHT + 10.0 {
                            return;
                        }

                        let wave_h = if show_waveform { WAVEFORM_HEIGHT } else { 0.0 };
                        let header_h = RULER_HEIGHT + wave_h;
                        let grid_x = ox + PIANO_WIDTH;
                        let grid_y = oy + header_h;
                        let grid_w = total_w - PIANO_WIDTH;
                        let grid_h = (total_h - header_h - LYRICS_HEIGHT).max(40.0);
                        let lyrics_y = grid_y + grid_h;

                        let grid_bounds = Bounds {
                            origin: point(px(grid_x), px(grid_y)),
                            size: size(px(grid_w), px(grid_h)),
                        };
                        let lyrics_bounds = Bounds {
                            origin: point(px(grid_x), px(lyrics_y)),
                            size: size(px(grid_w), px(LYRICS_HEIGHT)),
                        };
                        let ruler_bounds = Bounds {
                            origin: point(px(grid_x), px(oy)),
                            size: size(px(grid_w), px(RULER_HEIGHT)),
                        };
                        let wave_bounds = Bounds {
                            origin: point(px(grid_x), px(oy + RULER_HEIGHT)),
                            size: size(px(grid_w), px(wave_h)),
                        };
                        let piano_bounds = Bounds {
                            origin: point(px(ox), px(grid_y)),
                            size: size(px(PIANO_WIDTH), px(grid_h)),
                        };

                        let (bpm, audio_offset_ms, notes) = if let Some(doc) = &doc_opt {
                            (
                                doc.metadata.bpm.max(1),
                                doc.metadata.audio_offset_ms,
                                doc.notes.as_slice(),
                            )
                        } else {
                            (120, 0, &[][..])
                        };

                        let visible_start_ms = scroll_ms;
                        let visible_end_ms = scroll_ms + (grid_w as f64) / px_per_ms;

                        // Active pitches at current playhead (for piano gutter glow)
                        let mut playing_pitches = [false; 128];
                        if is_playing {
                            let chart_pos = playhead_ms - audio_offset_ms as f64;
                            for n in notes {
                                if (n.onset_ms as f64) <= chart_pos
                                    && chart_pos < (n.offset_ms as f64)
                                    && (0..=127).contains(&n.pitch)
                                {
                                    playing_pitches[n.pitch as usize] = true;
                                }
                            }
                        }
                        if let Some(p) = preview_pitch
                            && (0..=127).contains(&p)
                        {
                            playing_pitches[p as usize] = true;
                        }

                        // === 1. NOTE GRID ===
                        window.with_content_mask(Some(ContentMask { bounds: grid_bounds }), |window| {
                            let max_pitch = (top_pitch.ceil() as i32 + 1).clamp(0, 127);
                            let min_pitch = ((top_pitch - grid_h / row_height).floor() as i32 - 1)
                                .clamp(0, 127);

                            // Pitch row backgrounds
                            for pitch in min_pitch..=max_pitch {
                                let y = grid_y + (top_pitch - pitch as f32) * row_height;
                                let bg = if hover_pitch == Some(pitch) {
                                    theme::c(0x1f2535)
                                } else if is_black_key(pitch) {
                                    theme::c(theme::BG_BLACK_KEY_ROW)
                                } else {
                                    theme::c(theme::BG_WHITE_KEY_ROW)
                                };
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(grid_x), px(y)),
                                        size: size(px(grid_w), px(row_height)),
                                    },
                                    bg,
                                ));

                                // Row bottom separator (brighter on C notes)
                                let line_col = if pitch.rem_euclid(12) == 0 {
                                    theme::c(0x2e374d)
                                } else {
                                    theme::c(0x1c212f)
                                };
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(grid_x), px(y + row_height - 1.0)),
                                        size: size(px(grid_w), px(1.0)),
                                    },
                                    line_col,
                                ));
                            }

                            // Subtle background waveform behind grid
                            if show_waveform && let Some(audio) = &decoded_audio {
                                paint_waveform_bars(
                                    window,
                                    grid_bounds,
                                    audio,
                                    scroll_ms,
                                    px_per_ms,
                                    theme::ca(0x38bdf814),
                                );
                            }

                            // Musical grid lines aligned to audioOffsetMs + BPM
                            let b_ms = beat_ms(bpm);
                            let sub_ms = snap_step_ms(bpm, snap).unwrap_or(b_ms);
                            let offset_f = audio_offset_ms as f64;
                            let step_px = sub_ms * px_per_ms;

                            if step_px >= 6.0 {
                                let first_k = ((visible_start_ms - offset_f) / sub_ms).floor() as i64;
                                let last_k = ((visible_end_ms - offset_f) / sub_ms).ceil() as i64;
                                for k in first_k..=last_k {
                                    if k < 0 {
                                        continue;
                                    }
                                    let song_ms = offset_f + (k as f64) * sub_ms;
                                    let x = grid_x + ((song_ms - scroll_ms) * px_per_ms) as f32;
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: point(px(x), px(grid_y)),
                                            size: size(px(1.0), px(grid_h)),
                                        },
                                        theme::c(0x1e2433),
                                    ));
                                }
                            }

                            // Beat and bar lines
                            let first_beat = ((visible_start_ms - offset_f) / b_ms).floor() as i64;
                            let last_beat = ((visible_end_ms - offset_f) / b_ms).ceil() as i64;
                            for beat_idx in first_beat..=last_beat {
                                if beat_idx < 0 {
                                    continue;
                                }
                                let song_ms = offset_f + (beat_idx as f64) * b_ms;
                                let x = grid_x + ((song_ms - scroll_ms) * px_per_ms) as f32;
                                let is_bar = beat_idx.rem_euclid(4) == 0;
                                let col = if is_bar {
                                    theme::c(0x333c52)
                                } else {
                                    theme::c(0x252c3e)
                                };
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(x), px(grid_y)),
                                        size: size(px(if is_bar { 1.5 } else { 1.0 }), px(grid_h)),
                                    },
                                    col,
                                ));
                            }

                            // Chart 0ms (audioOffsetMs) line
                            if offset_f >= visible_start_ms && offset_f <= visible_end_ms {
                                let x0 = grid_x + ((offset_f - scroll_ms) * px_per_ms) as f32;
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(x0), px(grid_y)),
                                        size: size(px(1.5), px(grid_h)),
                                    },
                                    theme::ca(0xa855f788),
                                ));
                            }

                            // Notes
                            let chart_playhead = playhead_ms - offset_f;
                            for note in notes {
                                if note.pitch < min_pitch || note.pitch > max_pitch {
                                    continue;
                                }
                                let n_start = (note.onset_ms as f64) + offset_f;
                                let n_end = (note.offset_ms as f64) + offset_f;
                                if n_end < visible_start_ms || n_start > visible_end_ms {
                                    continue;
                                }
                                let x1 = grid_x + ((n_start - scroll_ms) * px_per_ms) as f32;
                                let x2 = grid_x + ((n_end - scroll_ms) * px_per_ms) as f32;
                                let w = (x2 - x1).max(4.0);
                                let y = grid_y + (top_pitch - note.pitch as f32) * row_height + 1.5;
                                let h = (row_height - 3.0).max(4.0);

                                let is_selected = selected_notes.contains(&note.uid);
                                let is_active_now = is_playing
                                    && (note.onset_ms as f64) <= chart_playhead
                                    && chart_playhead < (note.offset_ms as f64);

                                let (bg, border) = if is_active_now {
                                    (
                                        theme::c(theme::ACCENT_NOTE_PLAYING),
                                        theme::c(theme::ACCENT_NOTE_PLAYING_BORDER),
                                    )
                                } else if is_selected {
                                    (
                                        theme::c(theme::ACCENT_NOTE_SELECTED),
                                        theme::c(theme::ACCENT_NOTE_SELECTED_BORDER),
                                    )
                                } else {
                                    (
                                        theme::c(theme::ACCENT_NOTE),
                                        theme::c(theme::ACCENT_NOTE_BORDER),
                                    )
                                };

                                window.paint_quad(
                                    fill(
                                        Bounds {
                                            origin: point(px(x1), px(y)),
                                            size: size(px(w), px(h)),
                                        },
                                        bg,
                                    )
                                    .corner_radii(px(3.0))
                                    .border_widths(px(1.0))
                                    .border_color(border),
                                );

                                if w >= 30.0 && h >= 12.0 {
                                    let label = midi_note_name(note.pitch);
                                    let text_col = if is_selected || is_active_now {
                                        rgb(0x0f1117)
                                    } else {
                                        rgb(0xf8fafc)
                                    };
                                    paint_text(
                                        window,
                                        cx,
                                        &label,
                                        point(px(x1 + 5.0), px(y + (h - 11.0) * 0.5)),
                                        10.5,
                                        text_col,
                                    );
                                }
                            }

                            // Marquee box
                            if let Some((a, b)) = marquee {
                                let mx1 = ox + a.x.min(b.x);
                                let my1 = oy + a.y.min(b.y);
                                let mw = (a.x - b.x).abs();
                                let mh = (a.y - b.y).abs();
                                window.paint_quad(
                                    fill(
                                        Bounds {
                                            origin: point(px(mx1), px(my1)),
                                            size: size(px(mw), px(mh)),
                                        },
                                        theme::ca(0x4f8cff28),
                                    )
                                    .border_widths(px(1.0))
                                    .border_color(theme::c(theme::ACCENT_PRIMARY)),
                                );
                            }
                        });

                        // === 2. WAVEFORM STRIP ===
                        if show_waveform {
                            window.with_content_mask(Some(ContentMask { bounds: wave_bounds }), |window| {
                                window.paint_quad(fill(wave_bounds, theme::c(theme::BG_WAVEFORM)));
                                if let Some(audio) = &decoded_audio {
                                    paint_waveform_bars(
                                        window,
                                        wave_bounds,
                                        audio,
                                        scroll_ms,
                                        px_per_ms,
                                        theme::ca(0x38bdf8b8),
                                    );
                                } else {
                                    let msg = if audio_loading {
                                        "Decoding audio..."
                                    } else {
                                        "No audio loaded"
                                    };
                                    paint_text(
                                        window,
                                        cx,
                                        msg,
                                        point(px(grid_x + 12.0), px(oy + RULER_HEIGHT + 15.0)),
                                        11.0,
                                        if audio_loading {
                                            theme::c(theme::ACCENT_WAVEFORM)
                                        } else {
                                            theme::c(theme::TEXT_MUTED)
                                        },
                                    );
                                }
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(grid_x), px(oy + header_h - 1.0)),
                                        size: size(px(grid_w), px(1.0)),
                                    },
                                    theme::c(theme::BORDER),
                                ));
                            });
                        }

                        // === 3. TOP RULER ===
                        window.with_content_mask(Some(ContentMask { bounds: ruler_bounds }), |window| {
                            window.paint_quad(fill(ruler_bounds, theme::c(theme::BG_RULER)));

                            let b_ms = beat_ms(bpm);
                            let offset_f = audio_offset_ms as f64;
                            let bar_ms = b_ms * 4.0;
                            let bar_px = bar_ms * px_per_ms;
                            let bar_step = if bar_px < 48.0 {
                                ((48.0 / bar_px).ceil() as i64).max(1)
                            } else {
                                1
                            };

                            let first_bar = ((visible_start_ms - offset_f) / bar_ms).floor() as i64;
                            let last_bar = ((visible_end_ms - offset_f) / bar_ms).ceil() as i64;
                            for bar_idx in first_bar..=last_bar {
                                if bar_idx < 0 {
                                    continue;
                                }
                                let song_ms = offset_f + (bar_idx as f64) * bar_ms;
                                let x = grid_x + ((song_ms - scroll_ms) * px_per_ms) as f32;
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(x), px(oy + 14.0)),
                                        size: size(px(1.0), px(RULER_HEIGHT - 14.0)),
                                    },
                                    theme::c(0x475569),
                                ));
                                if bar_idx % bar_step == 0 {
                                    let label = format!("{}", bar_idx + 1);
                                    paint_text(
                                        window,
                                        cx,
                                        &label,
                                        point(px(x + 4.0), px(oy + 3.0)),
                                        10.5,
                                        theme::c(theme::TEXT_SECONDARY),
                                    );
                                    let tc = format_timecode(song_ms);
                                    if bar_px >= 90.0 {
                                        paint_text(
                                            window,
                                            cx,
                                            &tc,
                                            point(px(x + 4.0), px(oy + 15.0)),
                                            9.5,
                                            theme::c(theme::TEXT_MUTED),
                                        );
                                    }
                                }
                            }

                            // 0ms chart marker pill on ruler
                            if offset_f >= visible_start_ms - 40.0 && offset_f <= visible_end_ms + 40.0 {
                                let x0 = grid_x + ((offset_f - scroll_ms) * px_per_ms) as f32;
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(x0), px(oy)),
                                        size: size(px(2.0), px(RULER_HEIGHT)),
                                    },
                                    theme::c(theme::ACCENT_ZERO_MARKER),
                                ));
                            }

                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(grid_x), px(oy + RULER_HEIGHT - 1.0)),
                                    size: size(px(grid_w), px(1.0)),
                                },
                                theme::c(theme::BORDER),
                            ));
                        });

                        // === 3B. MUSICAL-SCORE LYRICS LANE ===
                        window.with_content_mask(Some(ContentMask { bounds: lyrics_bounds }), |window| {
                            window.paint_quad(fill(lyrics_bounds, theme::c(theme::BG_RULER)));

                            // Subtle bar dividers aligned with grid above
                            let b_ms = beat_ms(bpm);
                            let offset_f = audio_offset_ms as f64;
                            let bar_ms = b_ms * 4.0;
                            let first_bar = ((visible_start_ms - offset_f) / bar_ms).floor() as i64;
                            let last_bar = ((visible_end_ms - offset_f) / bar_ms).ceil() as i64;
                            for bar_idx in first_bar..=last_bar {
                                if bar_idx < 0 {
                                    continue;
                                }
                                let song_ms = offset_f + (bar_idx as f64) * bar_ms;
                                let x = grid_x + ((song_ms - scroll_ms) * px_per_ms) as f32;
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(x), px(lyrics_y)),
                                        size: size(px(1.0), px(LYRICS_HEIGHT)),
                                    },
                                    theme::c(0x2b3347),
                                ));
                            }

                            // Group lyrics by onset_ms so chord syllables never overlap
                            struct LyricItem {
                                onset_ms: i32,
                                max_offset_ms: i32,
                                text: String,
                                is_selected: bool,
                                is_active: bool,
                            }
                            let chart_playhead = playhead_ms - offset_f;
                            let mut items: Vec<LyricItem> = Vec::new();
                            for note in notes {
                                let Some(lyric) = &note.lyric else {
                                    continue;
                                };
                                let n_start = (note.onset_ms as f64) + offset_f;
                                let n_end = (note.offset_ms as f64) + offset_f;
                                if n_end < visible_start_ms - 400.0 || n_start > visible_end_ms {
                                    continue;
                                }
                                let sel = selected_notes.contains(&note.uid);
                                let act = is_playing
                                    && (note.onset_ms as f64) <= chart_playhead
                                    && chart_playhead < (note.offset_ms as f64);
                                if let Some(last) = items.last_mut()
                                    && last.onset_ms == note.onset_ms
                                {
                                    last.text.push_str(" / ");
                                    last.text.push_str(lyric);
                                    last.max_offset_ms = last.max_offset_ms.max(note.offset_ms);
                                    last.is_selected |= sel;
                                    last.is_active |= act;
                                } else {
                                    items.push(LyricItem {
                                        onset_ms: note.onset_ms,
                                        max_offset_ms: note.offset_ms,
                                        text: lyric.clone(),
                                        is_selected: sel,
                                        is_active: act,
                                    });
                                }
                            }

                            for item in items {
                                let x1 = grid_x
                                    + ((item.onset_ms as f64 + offset_f - scroll_ms) * px_per_ms)
                                        as f32;
                                let x2 = grid_x
                                    + ((item.max_offset_ms as f64 + offset_f - scroll_ms)
                                        * px_per_ms) as f32;
                                let est_text_w = item.text.chars().count() as f32 * 6.8;
                                let pill_w = (est_text_w + 10.0).max(18.0);
                                let pill_h = 20.0;
                                let pill_y = lyrics_y + (LYRICS_HEIGHT - pill_h) * 0.5;

                                let (bg_opt, border_opt, text_col) = if item.is_active {
                                    (
                                        Some(theme::ca(0x22c55e33)),
                                        Some(theme::c(theme::ACCENT_NOTE_PLAYING)),
                                        theme::c(theme::ACCENT_NOTE_PLAYING_BORDER),
                                    )
                                } else if item.is_selected {
                                    (
                                        Some(theme::ca(0xf59e0b33)),
                                        Some(theme::c(theme::ACCENT_NOTE_SELECTED)),
                                        theme::c(theme::ACCENT_NOTE_SELECTED_BORDER),
                                    )
                                } else {
                                    (None, None, theme::c(theme::TEXT_PRIMARY))
                                };

                                if let Some(bg) = bg_opt {
                                    window.paint_quad(
                                        fill(
                                            Bounds {
                                                origin: point(px(x1), px(pill_y)),
                                                size: size(px(pill_w), px(pill_h)),
                                            },
                                            bg,
                                        )
                                        .corner_radii(px(4.0))
                                        .border_widths(px(1.0))
                                        .border_color(border_opt.unwrap_or(bg)),
                                    );
                                }

                                // Score-style melisma extender line when note lasts beyond syllable
                                let ext_start = x1 + est_text_w + 8.0;
                                if !item.text.trim_end().ends_with('-') && x2 - ext_start > 14.0 {
                                    let ext_col = if item.is_active {
                                        theme::c(theme::ACCENT_NOTE_PLAYING)
                                    } else if item.is_selected {
                                        theme::c(theme::ACCENT_NOTE_SELECTED)
                                    } else {
                                        theme::c(theme::TEXT_MUTED)
                                    };
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: point(px(ext_start), px(lyrics_y + 21.0)),
                                            size: size(px((x2 - ext_start - 3.0).max(1.0)), px(1.0)),
                                        },
                                        ext_col,
                                    ));
                                }

                                paint_text(
                                    window,
                                    cx,
                                    &item.text,
                                    point(px(x1 + 4.0), px(lyrics_y + 9.0)),
                                    11.5,
                                    text_col,
                                );
                            }

                            // Top border separating note grid and lyrics lane
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(grid_x), px(lyrics_y)),
                                    size: size(px(grid_w), px(1.0)),
                                },
                                theme::c(theme::BORDER),
                            ));
                        });

                        // === 4. PLAYHEAD LINE & TRIANGLE ===
                        if playhead_ms >= visible_start_ms - 10.0 && playhead_ms <= visible_end_ms + 10.0 {
                            let px_pos = grid_x + ((playhead_ms - scroll_ms) * px_per_ms) as f32;
                            if px_pos >= grid_x && px_pos <= grid_x + grid_w {
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(px_pos - 0.75), px(oy)),
                                        size: size(px(1.5), px(total_h)),
                                    },
                                    theme::c(theme::ACCENT_PLAYHEAD),
                                ));
                                let mut tri = PathBuilder::fill();
                                tri.move_to(point(px(px_pos - 6.0), px(oy)));
                                tri.line_to(point(px(px_pos + 6.0), px(oy)));
                                tri.line_to(point(px(px_pos), px(oy + 9.0)));
                                tri.close();
                                if let Ok(path) = tri.build() {
                                    window.paint_path(path, theme::c(theme::ACCENT_PLAYHEAD));
                                }
                            }
                        }

                        // === 5. TOP-LEFT CORNER ===
                        window.paint_quad(
                            fill(
                                Bounds {
                                    origin: point(px(ox), px(oy)),
                                    size: size(px(PIANO_WIDTH), px(header_h)),
                                },
                                theme::c(theme::BG_PANEL),
                            )
                            .border_widths(Edges {
                                top: px(0.0),
                                left: px(0.0),
                                right: px(1.0),
                                bottom: px(1.0),
                            })
                            .border_color(theme::c(theme::BORDER)),
                        );
                        paint_text(
                            window,
                            cx,
                            "PITCH",
                            point(px(ox + 12.0), px(oy + 9.0)),
                            10.0,
                            theme::c(theme::TEXT_MUTED),
                        );

                        // === 6. PIANO GUTTER ===
                        window.with_content_mask(Some(ContentMask { bounds: piano_bounds }), |window| {
                            let max_pitch = (top_pitch.ceil() as i32 + 1).clamp(0, 127);
                            let min_pitch = ((top_pitch - grid_h / row_height).floor() as i32 - 1)
                                .clamp(0, 127);

                            for pitch in min_pitch..=max_pitch {
                                let y = grid_y + (top_pitch - pitch as f32) * row_height;
                                let black = is_black_key(pitch);
                                let active = playing_pitches[pitch as usize];
                                let key_bg = if active {
                                    if black {
                                        theme::c(theme::PIANO_BLACK_KEY_ACTIVE)
                                    } else {
                                        theme::c(theme::PIANO_WHITE_KEY_ACTIVE)
                                    }
                                } else if black {
                                    theme::c(theme::PIANO_BLACK_KEY)
                                } else {
                                    theme::c(theme::PIANO_WHITE_KEY)
                                };

                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(px(ox), px(y)),
                                        size: size(px(PIANO_WIDTH - 1.0), px(row_height - 0.5)),
                                    },
                                    key_bg,
                                ));

                                if pitch.rem_euclid(12) == 0 || hover_pitch == Some(pitch) || active {
                                    let label = midi_note_name(pitch);
                                    let text_col = if black && !active {
                                        theme::c(theme::TEXT_SECONDARY)
                                    } else {
                                        rgb(0x11141c)
                                    };
                                    paint_text(
                                        window,
                                        cx,
                                        &label,
                                        point(px(ox + 6.0), px(y + (row_height - 11.0) * 0.5)),
                                        10.0,
                                        text_col,
                                    );
                                }
                            }

                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(ox + PIANO_WIDTH - 1.0), px(grid_y)),
                                    size: size(px(1.0), px(grid_h)),
                                },
                                theme::c(theme::BORDER),
                            ));
                        });

                        // === 7. BOTTOM-LEFT LYRICS LABEL ===
                        window.paint_quad(
                            fill(
                                Bounds {
                                    origin: point(px(ox), px(lyrics_y)),
                                    size: size(px(PIANO_WIDTH), px(LYRICS_HEIGHT)),
                                },
                                theme::c(theme::BG_PANEL),
                            )
                            .border_widths(Edges {
                                top: px(1.0),
                                left: px(0.0),
                                right: px(1.0),
                                bottom: px(0.0),
                            })
                            .border_color(theme::c(theme::BORDER)),
                        );
                        paint_text(
                            window,
                            cx,
                            "LYRICS",
                            point(px(ox + 11.0), px(lyrics_y + 9.5)),
                            9.5,
                            theme::c(theme::TEXT_MUTED),
                        );
                    },
                )
                .size_full(),
            )
    }
}

fn paint_waveform_bars(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    audio: &crate::audio::DecodedAudio,
    scroll_ms: f64,
    px_per_ms: f64,
    color: Rgba,
) {
    if audio.waveform_peaks.is_empty() || px_per_ms <= 0.0 {
        return;
    }
    let bx = f32::from(bounds.origin.x);
    let by = f32::from(bounds.origin.y);
    let bw = f32::from(bounds.size.width).floor() as i32;
    let bh = f32::from(bounds.size.height);
    let mid_y = by + bh * 0.5;
    let half_max = (bh * 0.44).max(1.0);
    let bucket_ms = audio.peak_bucket_ms.max(1.0);

    for px_i in 0..bw {
        let ms_a = scroll_ms + (px_i as f64) / px_per_ms;
        let ms_b = scroll_ms + ((px_i + 1) as f64) / px_per_ms;
        if ms_b < 0.0 {
            continue;
        }
        let idx_a = (ms_a.max(0.0) / bucket_ms).floor() as usize;
        let idx_b = ((ms_b.max(0.0) / bucket_ms).ceil() as usize).max(idx_a + 1);
        if idx_a >= audio.waveform_peaks.len() {
            break;
        }
        let end = idx_b.min(audio.waveform_peaks.len());
        let mut peak = 0.0f32;
        for &v in &audio.waveform_peaks[idx_a..end] {
            if v > peak {
                peak = v;
            }
        }
        let bar_half = (peak * half_max).max(0.5);
        window.paint_quad(fill(
            Bounds {
                origin: point(px(bx + px_i as f32), px(mid_y - bar_half)),
                size: size(px(1.0), px(bar_half * 2.0)),
            },
            color,
        ));
    }
}

fn paint_text(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    origin: Point<Pixels>,
    font_size: f32,
    color: Rgba,
) {
    let run = TextRun {
        len: text.len(),
        font: Font::default(),
        color: color.into(),
        ..Default::default()
    };
    let line = window
        .text_system()
        .shape_line(SharedString::from(text.to_string()), px(font_size), &[run], None);
    let _ = line.paint(origin, px(font_size + 2.0), TextAlign::Left, None, window, cx);
}
