use crate::audio::{AudioEngine, DecodedAudio, decode_audio_file};
use crate::level::{
    EditorDocument, EditorNote, LevelNote, MAX_DIFFICULTY, MIN_DIFFICULTY, SnapDivision,
    ValidationIssue, save_level, snap_chart_ms, snap_step_ms, validate_document,
};
use crate::midi::MidiImportMode;
use crate::settings::AppSettings;
use anyhow::Result;
use gpui::*;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    Draw,
    Select,
}

#[derive(Debug, Clone)]
pub struct ClipboardNote {
    pub relative_onset_ms: i32,
    pub duration_ms: i32,
    pub pitch: i32,
    pub lyric: Option<String>,
}

#[derive(Debug, Clone)]
pub enum StoreEvent {
    DocumentLoaded,
    DocumentMutated,
    NotesImported,
}

pub struct EditorStore {
    pub audio: Arc<AudioEngine>,
    pub document: Option<EditorDocument>,
    pub decoded_audio: Option<Arc<DecodedAudio>>,
    pub audio_load_error: Option<String>,
    pub audio_loading: bool,
    audio_load_gen: u64,
    pub selected_notes: HashSet<u64>,
    pub clipboard: Vec<ClipboardNote>,
    pub tool: EditorTool,
    pub snap: SnapDivision,
    pub show_waveform: bool,
    pub show_inspector: bool,
    pub follow_playhead: bool,
    pub status_message: Option<(String, bool)>,
    pub preview_pitch: Option<i32>,
}

impl EventEmitter<StoreEvent> for EditorStore {}

impl EditorStore {
    pub fn new(audio: Arc<AudioEngine>, settings: &AppSettings) -> Self {
        Self {
            audio,
            document: None,
            decoded_audio: None,
            audio_load_error: None,
            audio_loading: false,
            audio_load_gen: 0,
            selected_notes: HashSet::new(),
            clipboard: Vec::new(),
            tool: EditorTool::Draw,
            snap: settings.default_snap,
            show_waveform: settings.show_waveform,
            show_inspector: settings.show_inspector,
            follow_playhead: settings.follow_playhead,
            status_message: None,
            preview_pitch: None,
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.status_message = Some((msg.into(), is_error));
        cx.notify();
    }

    pub fn apply_loaded_level(
        &mut self,
        doc: EditorDocument,
        audio_result: Option<std::result::Result<DecodedAudio, String>>,
        cx: &mut Context<Self>,
    ) {
        self.audio.stop();
        self.audio_load_gen = self.audio_load_gen.wrapping_add(1);
        self.audio_loading = false;
        self.selected_notes.clear();
        self.decoded_audio = None;
        self.audio_load_error = None;
        self.audio.clear_song();

        match audio_result {
            Some(Ok(decoded)) => {
                let arc = Arc::new(decoded);
                self.audio.load_song(Arc::clone(&arc));
                self.decoded_audio = Some(arc);
            }
            Some(Err(err)) => {
                self.audio_load_error = Some(err);
            }
            None => {}
        }

        self.document = Some(doc);
        self.sync_audio_chart();
        cx.emit(StoreEvent::DocumentLoaded);
        cx.notify();
    }

    pub fn reload_audio_from_doc(&mut self, cx: &mut Context<Self>) {
        self.decoded_audio = None;
        self.audio_load_error = None;
        self.audio_loading = false;
        self.audio_load_gen = self.audio_load_gen.wrapping_add(1);
        let load_gen = self.audio_load_gen;
        self.audio.clear_song();

        let Some(doc) = &self.document else {
            cx.notify();
            return;
        };
        let Some(audio_path) = doc.resolved_audio_path() else {
            self.audio_load_error = Some("Invalid audioFile path".to_string());
            cx.notify();
            return;
        };
        if !audio_path.is_file() {
            self.audio_load_error =
                Some(format!("Audio file '{}' not found", doc.metadata.audio_file));
            cx.notify();
            return;
        }

        self.audio_loading = true;
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { decode_audio_file(&audio_path) });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |store, cx| {
                if store.audio_load_gen != load_gen {
                    return;
                }
                store.audio_loading = false;
                match result {
                    Ok(decoded) => {
                        let arc = Arc::new(decoded);
                        store.audio.load_song(Arc::clone(&arc));
                        store.decoded_audio = Some(arc);
                        store.audio_load_error = None;
                    }
                    Err(err) => {
                        store.audio_load_error = Some(format!("Failed to decode audio: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn sync_audio_chart(&self) {
        if let Some(doc) = &self.document {
            self.audio.update_chart(
                &doc.notes,
                doc.metadata.audio_offset_ms,
                doc.metadata.bpm,
            );
        }
    }

    pub fn save_current(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(doc) = &mut self.document else {
            return Ok(());
        };
        doc.sort_notes();
        save_level(doc)?;
        doc.dirty = false;
        self.sync_audio_chart();
        self.set_status("Saved level.json", false, cx);
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
        Ok(())
    }

    pub fn validation_issues(&self) -> Vec<ValidationIssue> {
        self.document
            .as_ref()
            .map(validate_document)
            .unwrap_or_default()
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.document else {
            return;
        };
        if doc.undo() {
            let valid_uids: HashSet<u64> = doc.notes.iter().map(|n| n.uid).collect();
            self.selected_notes.retain(|id| valid_uids.contains(id));
            self.sync_audio_chart();
            self.set_status("Undo", false, cx);
            cx.emit(StoreEvent::DocumentMutated);
            cx.notify();
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.document else {
            return;
        };
        if doc.redo() {
            let valid_uids: HashSet<u64> = doc.notes.iter().map(|n| n.uid).collect();
            self.selected_notes.retain(|id| valid_uids.contains(id));
            self.sync_audio_chart();
            self.set_status("Redo", false, cx);
            cx.emit(StoreEvent::DocumentMutated);
            cx.notify();
        }
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected_notes.is_empty() {
            return;
        }
        let Some(doc) = &mut self.document else {
            return;
        };
        doc.push_undo();
        doc.notes.retain(|n| !self.selected_notes.contains(&n.uid));
        doc.dirty = true;
        self.selected_notes.clear();
        self.sync_audio_chart();
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        self.selected_notes = doc.notes.iter().map(|n| n.uid).collect();
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if !self.selected_notes.is_empty() {
            self.selected_notes.clear();
            cx.notify();
        }
    }

    pub fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.document else {
            return;
        };
        let selected: Vec<&EditorNote> = doc
            .notes
            .iter()
            .filter(|n| self.selected_notes.contains(&n.uid))
            .collect();
        if selected.is_empty() {
            return;
        }
        let min_onset = selected.iter().map(|n| n.onset_ms).min().unwrap_or(0);
        self.clipboard = selected
            .into_iter()
            .map(|n| ClipboardNote {
                relative_onset_ms: n.onset_ms - min_onset,
                duration_ms: (n.offset_ms - n.onset_ms).max(20),
                pitch: n.pitch,
                lyric: n.lyric.clone(),
            })
            .collect();
        self.set_status(
            format!("Copied {} note(s)", self.clipboard.len()),
            false,
            cx,
        );
    }

    pub fn paste_at_playhead(&mut self, cx: &mut Context<Self>) {
        if self.clipboard.is_empty() {
            return;
        }
        let pos_ms = self.audio.position_ms();
        let snap = self.snap;
        let Some(doc) = &mut self.document else {
            return;
        };
        let chart_ms = pos_ms - doc.metadata.audio_offset_ms as f64;
        let base_onset = snap_chart_ms(chart_ms, doc.metadata.bpm, snap);

        doc.push_undo();
        self.selected_notes.clear();
        for item in &self.clipboard {
            let uid = doc.alloc_uid();
            let onset = (base_onset + item.relative_onset_ms).max(0);
            let offset = onset + item.duration_ms.max(20);
            doc.notes.push(EditorNote {
                uid,
                onset_ms: onset,
                offset_ms: offset,
                pitch: item.pitch.clamp(0, 127),
                lyric: item.lyric.clone(),
            });
            self.selected_notes.insert(uid);
        }
        doc.sort_notes();
        doc.dirty = true;
        self.sync_audio_chart();
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected_notes.is_empty() {
            return;
        }
        let snap = self.snap;
        let Some(doc) = &mut self.document else {
            return;
        };
        let selected: Vec<EditorNote> = doc
            .notes
            .iter()
            .filter(|n| self.selected_notes.contains(&n.uid))
            .cloned()
            .collect();
        if selected.is_empty() {
            return;
        }
        let min_onset = selected.iter().map(|n| n.onset_ms).min().unwrap_or(0);
        let max_offset = selected.iter().map(|n| n.offset_ms).max().unwrap_or(0);
        let span = (max_offset - min_onset).max(
            snap_step_ms(doc.metadata.bpm, snap)
                .map(|s| s.round() as i32)
                .unwrap_or(250),
        );

        doc.push_undo();
        self.selected_notes.clear();
        for note in selected {
            let uid = doc.alloc_uid();
            let onset = note.onset_ms + span;
            let offset = note.offset_ms + span;
            doc.notes.push(EditorNote {
                uid,
                onset_ms: onset,
                offset_ms: offset,
                pitch: note.pitch,
                lyric: note.lyric.clone(),
            });
            self.selected_notes.insert(uid);
        }
        doc.sort_notes();
        doc.dirty = true;
        self.sync_audio_chart();
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn transpose_selected(&mut self, semitones: i32, cx: &mut Context<Self>) {
        if self.selected_notes.is_empty() || semitones == 0 {
            return;
        }
        let Some(doc) = &mut self.document else {
            return;
        };
        doc.push_undo();
        let mut preview = None;
        for note in &mut doc.notes {
            if self.selected_notes.contains(&note.uid) {
                note.pitch = (note.pitch + semitones).clamp(0, 127);
                if preview.is_none() {
                    preview = Some(note.pitch);
                }
            }
        }
        doc.dirty = true;
        self.sync_audio_chart();
        if let Some(p) = preview {
            self.audio.trigger_preview(p);
        }
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn nudge_selected(&mut self, delta_steps: i32, cx: &mut Context<Self>) {
        if self.selected_notes.is_empty() || delta_steps == 0 {
            return;
        }
        let snap = self.snap;
        let Some(doc) = &mut self.document else {
            return;
        };
        let step_ms = snap_step_ms(doc.metadata.bpm, snap)
            .map(|s| s.round() as i32)
            .unwrap_or(25)
            .max(1);
        let delta_ms = delta_steps * step_ms;

        let min_onset = doc
            .notes
            .iter()
            .filter(|n| self.selected_notes.contains(&n.uid))
            .map(|n| n.onset_ms)
            .min()
            .unwrap_or(0);
        let actual_delta = if min_onset + delta_ms < 0 {
            -min_onset
        } else {
            delta_ms
        };
        if actual_delta == 0 {
            return;
        }

        doc.push_undo();
        for note in &mut doc.notes {
            if self.selected_notes.contains(&note.uid) {
                note.onset_ms += actual_delta;
                note.offset_ms += actual_delta;
            }
        }
        doc.sort_notes();
        doc.dirty = true;
        self.sync_audio_chart();
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn quantize_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected_notes.is_empty() {
            return;
        }
        let snap = self.snap;
        if snap == SnapDivision::Off {
            self.set_status("Select a snap grid division before quantizing", true, cx);
            return;
        }
        let Some(doc) = &mut self.document else {
            return;
        };
        let bpm = doc.metadata.bpm;
        doc.push_undo();
        for note in &mut doc.notes {
            if self.selected_notes.contains(&note.uid) {
                let dur = (note.offset_ms - note.onset_ms).max(20);
                let snapped_onset = snap_chart_ms(note.onset_ms as f64, bpm, snap);
                note.onset_ms = snapped_onset;
                note.offset_ms = snapped_onset + dur;
            }
        }
        doc.sort_notes();
        doc.dirty = true;
        self.sync_audio_chart();
        self.set_status(format!("Quantized selection to {}", snap.label()), false, cx);
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn clear_selected_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.selected_notes.is_empty() {
            return;
        }
        let Some(doc) = &mut self.document else {
            return;
        };
        let has_any = doc
            .notes
            .iter()
            .any(|n| self.selected_notes.contains(&n.uid) && n.lyric.is_some());
        if !has_any {
            return;
        }
        doc.push_undo();
        for note in &mut doc.notes {
            if self.selected_notes.contains(&note.uid) {
                note.lyric = None;
            }
        }
        doc.dirty = true;
        self.set_status("Cleared lyrics on selected notes", false, cx);
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn set_format_version(&mut self, version: i32, cx: &mut Context<Self>) {
        let clamped = version.clamp(
            crate::level::MIN_FORMAT_VERSION,
            crate::level::CURRENT_FORMAT_VERSION,
        );
        let Some(doc) = &mut self.document else {
            return;
        };
        if doc.metadata.format_version == clamped {
            return;
        }
        doc.push_undo();
        doc.metadata.format_version = clamped;
        doc.dirty = true;
        self.set_status(format!("Format version set to v{clamped}"), false, cx);
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn set_difficulty(&mut self, difficulty: Option<i32>, cx: &mut Context<Self>) {
        let clamped = difficulty.map(|d| d.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY));
        let Some(doc) = &mut self.document else {
            return;
        };
        if doc.metadata.difficulty == clamped {
            return;
        }
        doc.push_undo();
        doc.metadata.difficulty = clamped;
        doc.dirty = true;
        let upgraded = if clamped.is_some() && doc.metadata.format_version < 3 {
            doc.metadata.format_version = 3;
            true
        } else {
            false
        };
        let status = match (clamped, upgraded) {
            (Some(d), true) => format!("Difficulty set to {d}/8 (upgraded format to v3)"),
            (Some(d), false) => format!("Difficulty set to {d}/8"),
            (None, _) => "Cleared difficulty rating".to_string(),
        };
        self.set_status(status, false, cx);
        cx.emit(StoreEvent::DocumentMutated);
        cx.notify();
    }

    pub fn import_notes(
        &mut self,
        notes: Vec<LevelNote>,
        mode: MidiImportMode,
        new_bpm: Option<i32>,
        source_summary: &str,
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(doc) = &mut self.document else {
            return 0;
        };

        doc.push_undo();
        if mode == MidiImportMode::Replace {
            doc.notes.clear();
        }
        self.selected_notes.clear();

        let mut has_lyrics = false;
        let count = notes.len();
        for note in notes {
            let onset_ms = note.onset_ms.max(0);
            let offset_ms = note.offset_ms.max(onset_ms.saturating_add(20));
            let pitch = note.pitch.clamp(0, 127);
            let lyric = note
                .lyric
                .map(|l| l.replace(['\r', '\n'], " ").trim().to_string())
                .filter(|l| !l.is_empty());
            if lyric.is_some() {
                has_lyrics = true;
            }
            let uid = doc.alloc_uid();
            doc.notes.push(EditorNote {
                uid,
                onset_ms,
                offset_ms,
                pitch,
                lyric,
            });
            self.selected_notes.insert(uid);
        }

        if has_lyrics && doc.metadata.format_version < 2 {
            doc.metadata.format_version = 2;
        }
        if let Some(bpm) = new_bpm {
            doc.metadata.bpm = bpm.clamp(1, 999);
        }

        doc.sort_notes();
        doc.dirty = true;
        let ver = doc.metadata.format_version;
        self.sync_audio_chart();

        let status = if new_bpm.is_some() && has_lyrics {
            format!("Imported {count} note(s) + lyrics from {source_summary} (v{ver}, BPM updated)")
        } else if has_lyrics {
            format!("Imported {count} note(s) + lyrics from {source_summary} (v{ver})")
        } else if new_bpm.is_some() {
            format!("Imported {count} note(s) from {source_summary} (BPM updated)")
        } else {
            format!("Imported {count} note(s) from {source_summary}")
        };
        self.set_status(status, false, cx);
        cx.emit(StoreEvent::NotesImported);
        cx.notify();
        count
    }

    pub fn select_next_note(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.document else {
            return;
        };
        doc.sort_notes();
        if self.selected_notes.len() != 1 {
            return;
        }
        let cur_uid = *self.selected_notes.iter().next().unwrap();
        let Some(idx) = doc.notes.iter().position(|n| n.uid == cur_uid) else {
            return;
        };
        if let Some(next_note) = doc.notes.get(idx + 1) {
            let next_uid = next_note.uid;
            let pitch = next_note.pitch;
            self.selected_notes.clear();
            self.selected_notes.insert(next_uid);
            self.audio.trigger_preview(pitch);
            cx.emit(StoreEvent::DocumentMutated);
            cx.notify();
        }
    }
}
