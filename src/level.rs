use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const MIN_FORMAT_VERSION: i32 = 1;
pub const CURRENT_FORMAT_VERSION: i32 = 3;
pub const MIN_DIFFICULTY: i32 = 1;
pub const MAX_DIFFICULTY: i32 = 8;
pub const MAX_HISTORY: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LevelDefinition {
    pub format_version: i32,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub bpm: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<i32>,
    pub audio_file: String,
    #[serde(default)]
    pub audio_offset_ms: i32,
    pub notes: Vec<LevelNote>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LevelNote {
    pub onset_ms: i32,
    pub offset_ms: i32,
    pub pitch: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyric: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelMetadata {
    pub format_version: i32,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub bpm: i32,
    pub difficulty: Option<i32>,
    pub audio_file: String,
    pub audio_offset_ms: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorNote {
    pub uid: u64,
    pub onset_ms: i32,
    pub offset_ms: i32,
    pub pitch: i32,
    pub lyric: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSnapshot {
    pub metadata: LevelMetadata,
    pub notes: Vec<EditorNote>,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryStack {
    undo_stack: Vec<DocumentSnapshot>,
    redo_stack: Vec<DocumentSnapshot>,
}

impl HistoryStack {
    pub fn push(&mut self, snapshot: DocumentSnapshot) {
        if self.undo_stack.last() == Some(&snapshot) {
            return;
        }
        self.undo_stack.push(snapshot);
        if self.undo_stack.len() > MAX_HISTORY {
            let overflow = self.undo_stack.len() - MAX_HISTORY;
            self.undo_stack.drain(0..overflow);
        }
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self, current: DocumentSnapshot) -> Option<DocumentSnapshot> {
        let prev = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(prev)
    }

    pub fn redo(&mut self, current: DocumentSnapshot) -> Option<DocumentSnapshot> {
        let next = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        Some(next)
    }
}

#[derive(Debug, Clone)]
pub struct EditorDocument {
    pub level_path: PathBuf,
    pub level_dir: PathBuf,
    pub metadata: LevelMetadata,
    pub notes: Vec<EditorNote>,
    pub next_uid: u64,
    pub dirty: bool,
    pub history: HistoryStack,
}

impl EditorDocument {
    pub fn from_definition(level_path: PathBuf, def: LevelDefinition) -> Result<Self> {
        let level_dir = level_path
            .parent()
            .context("Level path must have a parent directory")?
            .to_path_buf();
        let mut next_uid = 1u64;
        let mut notes: Vec<EditorNote> = def
            .notes
            .into_iter()
            .map(|n| {
                let uid = next_uid;
                next_uid += 1;
                EditorNote {
                    uid,
                    onset_ms: n.onset_ms,
                    offset_ms: n.offset_ms,
                    pitch: n.pitch,
                    lyric: n.lyric,
                }
            })
            .collect();
        notes.sort_by_key(|n| (n.onset_ms, n.pitch, n.offset_ms));
        Ok(Self {
            level_path,
            level_dir,
            metadata: LevelMetadata {
                format_version: def.format_version,
                id: def.id,
                title: def.title,
                artist: def.artist,
                bpm: def.bpm,
                difficulty: def.difficulty,
                audio_file: def.audio_file,
                audio_offset_ms: def.audio_offset_ms,
            },
            notes,
            next_uid,
            dirty: false,
            history: HistoryStack::default(),
        })
    }

    pub fn alloc_uid(&mut self) -> u64 {
        let uid = self.next_uid;
        self.next_uid += 1;
        uid
    }

    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            metadata: self.metadata.clone(),
            notes: self.notes.clone(),
        }
    }

    pub fn push_undo(&mut self) {
        let snap = self.snapshot();
        self.history.push(snap);
    }

    pub fn undo(&mut self) -> bool {
        let current = self.snapshot();
        if let Some(prev) = self.history.undo(current) {
            self.metadata = prev.metadata;
            self.notes = prev.notes;
            self.ensure_next_uid();
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        let current = self.snapshot();
        if let Some(next) = self.history.redo(current) {
            self.metadata = next.metadata;
            self.notes = next.notes;
            self.ensure_next_uid();
            self.dirty = true;
            true
        } else {
            false
        }
    }

    fn ensure_next_uid(&mut self) {
        let max_uid = self.notes.iter().map(|n| n.uid).max().unwrap_or(0);
        if self.next_uid <= max_uid {
            self.next_uid = max_uid + 1;
        }
    }

    pub fn sort_notes(&mut self) {
        self.notes
            .sort_by_key(|n| (n.onset_ms, n.pitch, n.offset_ms, n.uid));
    }

    pub fn resolved_audio_path(&self) -> Option<PathBuf> {
        resolve_relative_audio_path(&self.level_dir, &self.metadata.audio_file)
    }

    pub fn to_definition(&self) -> LevelDefinition {
        let mut sorted_notes: Vec<LevelNote> = self
            .notes
            .iter()
            .map(|n| LevelNote {
                onset_ms: n.onset_ms,
                offset_ms: n.offset_ms,
                pitch: n.pitch,
                lyric: n.lyric.clone(),
            })
            .collect();
        sorted_notes.sort_by_key(|n| (n.onset_ms, n.pitch, n.offset_ms));
        LevelDefinition {
            format_version: self.metadata.format_version,
            id: self.metadata.id.trim().to_string(),
            title: self.metadata.title.trim().to_string(),
            artist: self.metadata.artist.trim().to_string(),
            bpm: self.metadata.bpm,
            difficulty: self.metadata.difficulty,
            audio_file: self.metadata.audio_file.trim().replace('\\', "/"),
            audio_offset_ms: self.metadata.audio_offset_ms,
            notes: sorted_notes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub severity: IssueSeverity,
    pub message: String,
}

pub fn resolve_relative_audio_path(level_dir: &Path, audio_file: &str) -> Option<PathBuf> {
    let trimmed = audio_file.trim();
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed).is_absolute() || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return None;
    }
    if has_windows_drive_prefix(trimmed) {
        return None;
    }
    if trimmed.split(['/', '\\']).any(|seg| seg == "..") {
        return None;
    }
    let mut path = level_dir.to_path_buf();
    for seg in trimmed.split(['/', '\\']) {
        if !seg.is_empty() && seg != "." {
            path.push(seg);
        }
    }
    Some(path)
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

pub fn validate_definition(def: &LevelDefinition, level_dir: &Path) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    if !(MIN_FORMAT_VERSION..=CURRENT_FORMAT_VERSION).contains(&def.format_version) {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            message: format!(
                "Unsupported formatVersion {}; supported versions are {}-{}.",
                def.format_version, MIN_FORMAT_VERSION, CURRENT_FORMAT_VERSION
            ),
        });
    }

    if def.id.trim().is_empty() {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            message: "Level ID must not be empty.".to_string(),
        });
    }

    if def.title.trim().is_empty() {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            message: "Level title must not be empty.".to_string(),
        });
    }

    if def.artist.trim().is_empty() {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            message: "Artist must not be empty.".to_string(),
        });
    }

    if def.bpm <= 0 {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            message: "BPM must be greater than 0.".to_string(),
        });
    }

    if let Some(difficulty) = def.difficulty {
        if def.format_version < 3 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                message: "difficulty requires formatVersion 3.".to_string(),
            });
        }
        if !(MIN_DIFFICULTY..=MAX_DIFFICULTY).contains(&difficulty) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                message: format!(
                    "difficulty {} must be between {} and {}.",
                    difficulty, MIN_DIFFICULTY, MAX_DIFFICULTY
                ),
            });
        }
    }

    let audio_trimmed = def.audio_file.trim();
    if audio_trimmed.is_empty() {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Error,
            message: "audioFile must not be empty.".to_string(),
        });
    } else {
        if audio_trimmed.contains('\\') {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                message: "audioFile must use '/' path separators.".to_string(),
            });
        }
        match resolve_relative_audio_path(level_dir, audio_trimmed) {
            None => {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    message: "audioFile must be a relative path inside the level folder without '..'.".to_string(),
                });
            }
            Some(audio_path) => {
                if !audio_path.is_file() {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        message: format!("Audio file '{}' was not found.", audio_trimmed),
                    });
                }
            }
        }
        if !audio_trimmed.to_ascii_lowercase().ends_with(".ogg") {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                message: "SMTGame loads external audio via AudioStreamOggVorbis; consider using an .ogg file for in-game playback.".to_string(),
            });
        }
    }

    let mut prev_onset = -1;
    let mut order_warned = false;
    for (idx, note) in def.notes.iter().enumerate() {
        if note.onset_ms < 0 || note.offset_ms <= note.onset_ms {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                message: format!(
                    "Note #{} has invalid timing (onsetMs={}, offsetMs={}).",
                    idx + 1,
                    note.onset_ms,
                    note.offset_ms
                ),
            });
        }
        if !(0..=127).contains(&note.pitch) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                message: format!(
                    "Note #{} pitch {} is outside MIDI range 0..127.",
                    idx + 1,
                    note.pitch
                ),
            });
        }
        if let Some(lyric) = &note.lyric {
            if def.format_version < 2 {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!(
                        "Note #{} has a lyric, which requires formatVersion 2 or higher.",
                        idx + 1
                    ),
                });
            }
            if lyric.trim().is_empty() {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!(
                        "Note #{} has an empty or whitespace-only lyric.",
                        idx + 1
                    ),
                });
            }
            if lyric.contains('\n') || lyric.contains('\r') {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!("Note #{} lyric must be a single line.", idx + 1),
                });
            }
        }
        if note.onset_ms < prev_onset && !order_warned {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                message: "Notes are not ordered by nondecreasing onsetMs.".to_string(),
            });
            order_warned = true;
        }
        prev_onset = note.onset_ms;
    }

    issues
}

pub fn validate_document(doc: &EditorDocument) -> Vec<ValidationIssue> {
    let mut def = LevelDefinition {
        format_version: doc.metadata.format_version,
        id: doc.metadata.id.clone(),
        title: doc.metadata.title.clone(),
        artist: doc.metadata.artist.clone(),
        bpm: doc.metadata.bpm,
        difficulty: doc.metadata.difficulty,
        audio_file: doc.metadata.audio_file.clone(),
        audio_offset_ms: doc.metadata.audio_offset_ms,
        notes: doc
            .notes
            .iter()
            .map(|n| LevelNote {
                onset_ms: n.onset_ms,
                offset_ms: n.offset_ms,
                pitch: n.pitch,
                lyric: n.lyric.clone(),
            })
            .collect(),
    };
    // Notes are automatically sorted on save, so keep the validation focused on actual note invariants.
    def.notes.sort_by_key(|n| (n.onset_ms, n.pitch, n.offset_ms));
    validate_definition(&def, &doc.level_dir)
}

pub fn load_level_definition(path: &Path) -> Result<LevelDefinition> {
    let content = fs::read_to_string(path)
        .with_context(|| format!("Failed to read level file '{}'", path.display()))?;
    let def: LevelDefinition = serde_json::from_str(&content)
        .with_context(|| format!("Failed to parse JSON in '{}'", path.display()))?;
    if !(MIN_FORMAT_VERSION..=CURRENT_FORMAT_VERSION).contains(&def.format_version) {
        bail!(
            "Unsupported formatVersion {} (supported: {}-{})",
            def.format_version,
            MIN_FORMAT_VERSION,
            CURRENT_FORMAT_VERSION
        );
    }
    Ok(def)
}

pub fn load_level(path: &Path) -> Result<EditorDocument> {
    let def = load_level_definition(path)?;
    EditorDocument::from_definition(path.to_path_buf(), def)
}

pub fn save_level(doc: &EditorDocument) -> Result<()> {
    let def = doc.to_definition();
    let json = serde_json::to_string_pretty(&def).context("Failed to serialize level JSON")?;
    if let Some(parent) = doc.level_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory '{}'", parent.display()))?;
    }
    fs::write(&doc.level_path, format!("{json}\n"))
        .with_context(|| format!("Failed to write '{}'", doc.level_path.display()))?;
    Ok(())
}

pub fn midi_note_name(pitch: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let pc = pitch.rem_euclid(12) as usize;
    let octave = pitch.div_euclid(12) - 1;
    format!("{}{}", NAMES[pc], octave)
}

pub fn is_black_key(pitch: i32) -> bool {
    matches!(pitch.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapDivision {
    Off,
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    Triplet,
}

impl SnapDivision {
    pub const ALL: [SnapDivision; 8] = [
        SnapDivision::Whole,
        SnapDivision::Half,
        SnapDivision::Quarter,
        SnapDivision::Eighth,
        SnapDivision::Sixteenth,
        SnapDivision::ThirtySecond,
        SnapDivision::Triplet,
        SnapDivision::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SnapDivision::Off => "Off",
            SnapDivision::Whole => "1/1",
            SnapDivision::Half => "1/2",
            SnapDivision::Quarter => "1/4",
            SnapDivision::Eighth => "1/8",
            SnapDivision::Sixteenth => "1/16",
            SnapDivision::ThirtySecond => "1/32",
            SnapDivision::Triplet => "1/3",
        }
    }

    pub fn beats(self) -> Option<f64> {
        match self {
            SnapDivision::Off => None,
            SnapDivision::Whole => Some(4.0),
            SnapDivision::Half => Some(2.0),
            SnapDivision::Quarter => Some(1.0),
            SnapDivision::Eighth => Some(0.5),
            SnapDivision::Sixteenth => Some(0.25),
            SnapDivision::ThirtySecond => Some(0.125),
            SnapDivision::Triplet => Some(1.0 / 3.0),
        }
    }
}

pub fn beat_ms(bpm: i32) -> f64 {
    60_000.0 / bpm.max(1) as f64
}

pub fn snap_step_ms(bpm: i32, snap: SnapDivision) -> Option<f64> {
    snap.beats().map(|b| beat_ms(bpm) * b)
}

pub fn snap_chart_ms(chart_ms: f64, bpm: i32, snap: SnapDivision) -> i32 {
    let clamped = chart_ms.max(0.0);
    if let Some(step) = snap_step_ms(bpm, snap) {
        let snapped = (clamped / step).round() * step;
        snapped.round().max(0.0) as i32
    } else {
        clamped.round().max(0.0) as i32
    }
}

pub fn default_note_duration_ms(bpm: i32, snap: SnapDivision) -> i32 {
    snap_step_ms(bpm, snap)
        .map(|s| s.round() as i32)
        .unwrap_or(250)
        .max(20)
}

pub fn ms_to_bar_beat(chart_ms: f64, bpm: i32) -> (i32, i32, i32) {
    let b_ms = beat_ms(bpm);
    let total_beats = chart_ms / b_ms;
    if total_beats < 0.0 {
        return (0, 1, 0);
    }
    let total_beats_int = total_beats.floor() as i32;
    let bar = total_beats_int.div_euclid(4) + 1;
    let beat = total_beats_int.rem_euclid(4) + 1;
    let sixteenth = ((total_beats - total_beats.floor()) * 4.0).floor() as i32 + 1;
    (bar, beat, sixteenth.clamp(1, 4))
}

pub fn format_timecode(ms: f64) -> String {
    let sign = if ms < 0.0 { "-" } else { "" };
    let abs_ms = ms.abs().round() as u64;
    let minutes = abs_ms / 60_000;
    let seconds = (abs_ms % 60_000) / 1_000;
    let millis = abs_ms % 1_000;
    format!("{sign}{minutes:02}:{seconds:02}.{millis:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_names_and_keys() {
        assert_eq!(midi_note_name(60), "C4");
        assert_eq!(midi_note_name(69), "A4");
        assert_eq!(midi_note_name(0), "C-1");
        assert_eq!(midi_note_name(61), "C#4");
        assert!(!is_black_key(60));
        assert!(is_black_key(61));
        assert!(!is_black_key(64));
    }

    #[test]
    fn snap_and_bar_beat_math() {
        // 120 BPM => 500ms per quarter note, 250ms per eighth note
        assert_eq!(snap_chart_ms(260.0, 120, SnapDivision::Eighth), 250);
        assert_eq!(snap_chart_ms(390.0, 120, SnapDivision::Eighth), 500);
        assert_eq!(snap_chart_ms(-40.0, 120, SnapDivision::Quarter), 0);
        assert_eq!(ms_to_bar_beat(0.0, 120), (1, 1, 1));
        assert_eq!(ms_to_bar_beat(500.0, 120), (1, 2, 1));
        assert_eq!(ms_to_bar_beat(2000.0, 120), (2, 1, 1));
        assert_eq!(format_timecode(65432.0), "01:05.432");
        assert_eq!(format_timecode(-120.0), "-00:00.120");
    }

    #[test]
    fn validation_catches_bad_fields_and_audio_paths() {
        let dir = std::env::temp_dir().join("smt_level_validation_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("song.ogg"), b"dummy").unwrap();

        let valid = LevelDefinition {
            format_version: 1,
            id: "test-song".into(),
            title: "Test Song".into(),
            artist: "Tester".into(),
            bpm: 120,
            difficulty: None,
            audio_file: "song.ogg".into(),
            audio_offset_ms: -25,
            notes: vec![
                LevelNote {
                    onset_ms: 100,
                    offset_ms: 300,
                    pitch: 60,
                    lyric: None,
                },
                LevelNote {
                    onset_ms: 100,
                    offset_ms: 400,
                    pitch: 64,
                    lyric: None,
                },
            ],
        };
        assert!(validate_definition(&valid, &dir).is_empty());

        let mut invalid = valid.clone();
        invalid.audio_file = "../song.ogg".into();
        invalid.bpm = 0;
        invalid.notes.push(LevelNote {
            onset_ms: 50,
            offset_ms: 50,
            pitch: 130,
            lyric: Some("oops".into()),
        });
        let issues = validate_definition(&invalid, &dir);
        assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error && i.message.contains("BPM")));
        assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error && i.message.contains("relative path")));
        assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error && i.message.contains("invalid timing")));
        assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error && i.message.contains("MIDI range")));
        assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error && i.message.contains("formatVersion 2")));
        assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error && i.message.contains("ordered")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v2_lyrics_roundtrip_and_validation() {
        let dir = std::env::temp_dir().join("smt_level_v2_lyrics_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("song.ogg"), b"dummy").unwrap();
        let path = dir.join("level.json");

        let def = LevelDefinition {
            format_version: 2,
            id: "lyrics-test".into(),
            title: "Lyrics Test".into(),
            artist: "Singer".into(),
            bpm: 120,
            difficulty: None,
            audio_file: "song.ogg".into(),
            audio_offset_ms: 0,
            notes: vec![
                LevelNote {
                    onset_ms: 100,
                    offset_ms: 400,
                    pitch: 60,
                    lyric: Some("Hel-".into()),
                },
                LevelNote {
                    onset_ms: 400,
                    offset_ms: 700,
                    pitch: 62,
                    lyric: None,
                },
                LevelNote {
                    onset_ms: 700,
                    offset_ms: 1000,
                    pitch: 64,
                    lyric: Some("lo".into()),
                },
            ],
        };
        assert!(validate_definition(&def, &dir).is_empty());

        let doc = EditorDocument::from_definition(path.clone(), def).unwrap();
        save_level(&doc).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"formatVersion\": 2"));
        assert!(text.contains("\"lyric\": \"Hel-\""));
        assert_eq!(text.matches("\"lyric\"").count(), 2);

        let reloaded = load_level(&path).unwrap();
        assert_eq!(reloaded.metadata.format_version, 2);
        assert_eq!(reloaded.notes[0].lyric.as_deref(), Some("Hel-"));
        assert_eq!(reloaded.notes[1].lyric, None);
        assert_eq!(reloaded.notes[2].lyric.as_deref(), Some("lo"));

        let mut bad = reloaded.to_definition();
        bad.notes[0].lyric = Some("   ".into());
        bad.notes[2].lyric = Some("two\nlines".into());
        let issues = validate_definition(&bad, &dir);
        assert!(issues.iter().any(|i| i.message.contains("whitespace-only")));
        assert!(issues.iter().any(|i| i.message.contains("single line")));

        bad.format_version = 4;
        let v4_issues = validate_definition(&bad, &dir);
        assert!(v4_issues.iter().any(|i| i.message.contains("Unsupported formatVersion 4")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v3_difficulty_roundtrip_and_validation() {
        let dir = std::env::temp_dir().join("smt_level_v3_difficulty_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("song.ogg"), b"dummy").unwrap();
        let path = dir.join("level.json");

        let def = LevelDefinition {
            format_version: 3,
            id: "diff-test".into(),
            title: "Difficulty Test".into(),
            artist: "Charter".into(),
            bpm: 128,
            difficulty: Some(5),
            audio_file: "song.ogg".into(),
            audio_offset_ms: 0,
            notes: vec![LevelNote {
                onset_ms: 250,
                offset_ms: 500,
                pitch: 64,
                lyric: Some("Hey".into()),
            }],
        };
        assert!(validate_definition(&def, &dir).is_empty());

        let doc = EditorDocument::from_definition(path.clone(), def.clone()).unwrap();
        save_level(&doc).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"formatVersion\": 3"));
        assert!(text.contains("\"difficulty\": 5"));
        assert!(text.contains("\"lyric\": \"Hey\""));

        let reloaded = load_level(&path).unwrap();
        assert_eq!(reloaded.metadata.format_version, 3);
        assert_eq!(reloaded.metadata.difficulty, Some(5));
        assert_eq!(reloaded.notes[0].lyric.as_deref(), Some("Hey"));

        // Optional difficulty omitted when None
        let mut unrated = def.clone();
        unrated.difficulty = None;
        assert!(validate_definition(&unrated, &dir).is_empty());
        let unrated_doc = EditorDocument::from_definition(path.clone(), unrated).unwrap();
        save_level(&unrated_doc).unwrap();
        let unrated_text = fs::read_to_string(&path).unwrap();
        assert!(!unrated_text.contains("\"difficulty\""));

        // Boundaries 1 and 8 are valid; 0 and 9 are invalid
        let mut boundary = def.clone();
        boundary.difficulty = Some(1);
        assert!(validate_definition(&boundary, &dir).is_empty());
        boundary.difficulty = Some(8);
        assert!(validate_definition(&boundary, &dir).is_empty());

        boundary.difficulty = Some(0);
        assert!(
            validate_definition(&boundary, &dir)
                .iter()
                .any(|i| i.severity == IssueSeverity::Error && i.message.contains("between 1 and 8"))
        );
        boundary.difficulty = Some(9);
        assert!(
            validate_definition(&boundary, &dir)
                .iter()
                .any(|i| i.severity == IssueSeverity::Error && i.message.contains("between 1 and 8"))
        );

        // Difficulty rejected in v1 and v2
        let mut wrong_ver = def.clone();
        wrong_ver.difficulty = Some(4);
        wrong_ver.format_version = 1;
        wrong_ver.notes.clear();
        assert!(
            validate_definition(&wrong_ver, &dir)
                .iter()
                .any(|i| i.severity == IssueSeverity::Error && i.message.contains("formatVersion 3"))
        );
        wrong_ver.format_version = 2;
        assert!(
            validate_definition(&wrong_ver, &dir)
                .iter()
                .any(|i| i.severity == IssueSeverity::Error && i.message.contains("formatVersion 3"))
        );

        // Unsupported formatVersion 4 rejected by loader
        let mut v4 = def;
        v4.format_version = 4;
        let v4_json = serde_json::to_string_pretty(&v4).unwrap();
        fs::write(&path, v4_json).unwrap();
        assert!(load_level_definition(&path).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_sorts_notes_and_preserves_camel_case() {
        let dir = std::env::temp_dir().join("smt_level_save_sort_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("song.ogg"), b"dummy").unwrap();
        let path = dir.join("level.json");

        let def = LevelDefinition {
            format_version: 1,
            id: "sort-test".into(),
            title: "Sort Test".into(),
            artist: "Artist".into(),
            bpm: 140,
            difficulty: None,
            audio_file: "song.ogg".into(),
            audio_offset_ms: 15,
            notes: vec![
                LevelNote {
                    onset_ms: 500,
                    offset_ms: 700,
                    pitch: 64,
                    lyric: None,
                },
                LevelNote {
                    onset_ms: 200,
                    offset_ms: 400,
                    pitch: 60,
                    lyric: None,
                },
            ],
        };
        let doc = EditorDocument::from_definition(path.clone(), def).unwrap();
        save_level(&doc).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"formatVersion\": 1"));
        assert!(text.contains("\"audioOffsetMs\": 15"));
        assert!(text.contains("\"onsetMs\": 200"));
        assert!(!text.contains("\"lyric\""));

        let reloaded = load_level(&path).unwrap();
        assert_eq!(reloaded.metadata.format_version, 1);
        assert_eq!(reloaded.notes[0].onset_ms, 200);
        assert_eq!(reloaded.notes[1].onset_ms, 500);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_real_smtgame_sample_level_if_present() {
        let sample = Path::new(r"c:\Users\basvt\Documents\SMTGame\levels\ballad-of-lucy-gray\level.json");
        if sample.exists() {
            let doc = load_level(sample).expect("ballad-of-lucy-gray should load cleanly");
            assert_eq!(doc.metadata.id, "ballad-of-lucy-gray");
            assert!(!doc.notes.is_empty());
            let issues = validate_document(&doc);
            assert!(
                issues.iter().all(|i| i.severity != IssueSeverity::Error),
                "unexpected errors: {issues:?}"
            );
        }
    }
}
