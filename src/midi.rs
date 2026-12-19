use crate::level::{LevelNote, SnapDivision, snap_chart_ms};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_US_PER_QUARTER: u32 = 500_000; // 120 BPM
const MIN_NOTE_DURATION_MS: i32 = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiNote {
    pub onset_ms: i32,
    pub offset_ms: i32,
    pub pitch: i32,
    pub velocity: u8,
    pub channel: u8,
    pub lyric: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiTrack {
    pub id: usize,
    pub track_number: usize,
    pub split_channel: Option<u8>,
    pub name: Option<String>,
    pub instrument: Option<String>,
    pub program: Option<u8>,
    pub channels: Vec<u8>,
    pub is_percussion: bool,
    pub notes: Vec<MidiNote>,
    pub min_pitch: i32,
    pub max_pitch: i32,
    pub first_onset_ms: i32,
    pub last_offset_ms: i32,
    pub lyric_count: usize,
}

impl MidiTrack {
    pub fn display_name(&self) -> String {
        if let Some(name) = self.name.as_deref().filter(|s| !s.is_empty()) {
            return name.to_string();
        }
        if let Some(inst) = self.instrument.as_deref().filter(|s| !s.is_empty()) {
            return inst.to_string();
        }
        if self.is_percussion {
            return "Drums / Percussion".to_string();
        }
        if let Some(prog) = self.program {
            return gm_program_name(prog).to_string();
        }
        if let Some(ch) = self.split_channel {
            return format!("Channel {}", ch + 1);
        }
        format!("Track {}", self.track_number)
    }

    pub fn channel_summary(&self) -> String {
        if self.channels.is_empty() {
            return "—".to_string();
        }
        if self.channels.len() == 1 {
            let ch = self.channels[0];
            if ch == 9 {
                return "Ch 10 (Drums)".to_string();
            }
            return format!("Ch {}", ch + 1);
        }
        let list: Vec<String> = self
            .channels
            .iter()
            .map(|ch| {
                if *ch == 9 {
                    "10*".to_string()
                } else {
                    (ch + 1).to_string()
                }
            })
            .collect();
        format!("Ch {}", list.join(", "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMidi {
    pub path: PathBuf,
    pub file_name: String,
    pub format: u16,
    pub raw_track_count: usize,
    pub initial_bpm: Option<i32>,
    pub has_tempo_changes: bool,
    pub duration_ms: i32,
    pub tracks: Vec<MidiTrack>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiImportMode {
    Replace,
    Merge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiImportOptions {
    pub mode: MidiImportMode,
    pub offset_ms: i32,
    pub trim_leading_silence: bool,
    pub transpose_semitones: i32,
    pub import_lyrics: bool,
    pub quantize_snap: Option<SnapDivision>,
    pub apply_midi_bpm: bool,
}

impl ParsedMidi {
    pub fn recommended_track_id(&self) -> Option<usize> {
        if let Some(t) = self
            .tracks
            .iter()
            .find(|t| !t.is_percussion && t.lyric_count > 0)
        {
            return Some(t.id);
        }
        if let Some(t) = self.tracks.iter().find(|t| !t.is_percussion) {
            return Some(t.id);
        }
        self.tracks.first().map(|t| t.id)
    }

    pub fn build_import_notes(
        &self,
        selected_track_ids: &HashSet<usize>,
        options: &MidiImportOptions,
        current_level_bpm: i32,
    ) -> Vec<LevelNote> {
        let mut raw: Vec<&MidiNote> = Vec::new();
        for track in &self.tracks {
            if selected_track_ids.contains(&track.id) {
                raw.extend(track.notes.iter());
            }
        }
        if raw.is_empty() {
            return Vec::new();
        }

        let trim_base_ms = if options.trim_leading_silence {
            raw.iter().map(|n| n.onset_ms).min().unwrap_or(0)
        } else {
            0
        };

        let effective_bpm = if options.apply_midi_bpm {
            self.initial_bpm.unwrap_or(current_level_bpm)
        } else {
            current_level_bpm
        }
        .max(1);

        let quantize_snap = options.quantize_snap.filter(|s| *s != SnapDivision::Off);

        let mut out = Vec::with_capacity(raw.len());
        for note in raw {
            let shifted_onset = (note.onset_ms as i64) - (trim_base_ms as i64) + (options.offset_ms as i64);
            let shifted_offset = (note.offset_ms as i64) - (trim_base_ms as i64) + (options.offset_ms as i64);
            if shifted_offset <= 0 {
                continue;
            }
            let mut onset = shifted_onset.max(0).min(i32::MAX as i64) as i32;
            let raw_offset = shifted_offset.max(onset as i64 + 1).min(i32::MAX as i64) as i32;
            let dur = (raw_offset - onset).max(MIN_NOTE_DURATION_MS);

            if let Some(snap) = quantize_snap {
                onset = snap_chart_ms(onset as f64, effective_bpm, snap);
            }
            let offset = onset.saturating_add(dur).max(onset.saturating_add(MIN_NOTE_DURATION_MS));
            if offset <= onset {
                continue;
            }

            let pitch = (note.pitch + options.transpose_semitones).clamp(0, 127);
            let lyric = if options.import_lyrics {
                note.lyric.clone().filter(|l| !l.trim().is_empty())
            } else {
                None
            };

            out.push(LevelNote {
                onset_ms: onset,
                offset_ms: offset,
                pitch,
                lyric,
            });
        }

        out.sort_by_key(|n| (n.onset_ms, n.pitch, n.offset_ms));
        out
    }
}

pub fn parse_midi_file(path: &Path) -> Result<ParsedMidi> {
    let bytes =
        fs::read(path).with_context(|| format!("Failed to read MIDI file '{}'", path.display()))?;
    parse_midi_bytes(&bytes, path.to_path_buf())
}

#[derive(Debug, Clone, Copy)]
enum TimeDivision {
    Metrical { tpq: u16 },
    Smpte { ticks_per_sec: f64 },
}

#[derive(Debug, Clone)]
struct RawNote {
    onset_tick: u64,
    offset_tick: u64,
    pitch: u8,
    velocity: u8,
    channel: u8,
    lyric: Option<String>,
}

#[derive(Debug, Clone)]
struct RawLyric {
    tick: u64,
    text: String,
}

#[derive(Debug, Clone)]
struct TempoEvent {
    tick: u64,
    us_per_quarter: u32,
}

#[derive(Debug, Clone)]
struct TempoSegment {
    start_tick: u64,
    start_ms: f64,
    us_per_quarter: u32,
}

struct TempoMap {
    division: TimeDivision,
    segments: Vec<TempoSegment>,
    initial_bpm: Option<i32>,
    has_tempo_changes: bool,
}

impl TempoMap {
    fn from_events(division: TimeDivision, mut events: Vec<TempoEvent>) -> Self {
        match division {
            TimeDivision::Smpte { .. } => Self {
                division,
                segments: Vec::new(),
                initial_bpm: None,
                has_tempo_changes: false,
            },
            TimeDivision::Metrical { tpq } => {
                // Sort stably so later events at the same tick win when deduplicating.
                events.sort_by_key(|e| e.tick);
                let mut deduped: Vec<TempoEvent> = Vec::new();
                for ev in events {
                    if ev.us_per_quarter == 0 {
                        continue;
                    }
                    if let Some(last) = deduped.last_mut()
                        && last.tick == ev.tick
                    {
                        last.us_per_quarter = ev.us_per_quarter;
                    } else {
                        deduped.push(ev);
                    }
                }

                let mut segments = Vec::new();
                if deduped.first().is_none_or(|e| e.tick > 0) {
                    segments.push(TempoSegment {
                        start_tick: 0,
                        start_ms: 0.0,
                        us_per_quarter: DEFAULT_US_PER_QUARTER,
                    });
                }

                let tpq_f = tpq as f64;
                for ev in deduped {
                    if let Some(prev) = segments.last() {
                        let dt_ticks = ev.tick.saturating_sub(prev.start_tick) as f64;
                        let dt_ms = (dt_ticks * prev.us_per_quarter as f64) / (tpq_f * 1000.0);
                        segments.push(TempoSegment {
                            start_tick: ev.tick,
                            start_ms: prev.start_ms + dt_ms,
                            us_per_quarter: ev.us_per_quarter,
                        });
                    } else {
                        segments.push(TempoSegment {
                            start_tick: ev.tick,
                            start_ms: 0.0,
                            us_per_quarter: ev.us_per_quarter,
                        });
                    }
                }

                let first_us = segments
                    .first()
                    .map(|s| s.us_per_quarter)
                    .unwrap_or(DEFAULT_US_PER_QUARTER);
                let initial_bpm = Some(
                    (60_000_000.0 / first_us as f64)
                        .round()
                        .clamp(1.0, 999.0) as i32,
                );
                let distinct: BTreeSet<u32> = segments.iter().map(|s| s.us_per_quarter).collect();
                let has_tempo_changes = distinct.len() > 1;

                Self {
                    division,
                    segments,
                    initial_bpm,
                    has_tempo_changes,
                }
            }
        }
    }

    fn tick_to_ms(&self, tick: u64) -> f64 {
        match self.division {
            TimeDivision::Smpte { ticks_per_sec } => (tick as f64 / ticks_per_sec) * 1000.0,
            TimeDivision::Metrical { tpq } => {
                let idx = self.segments.partition_point(|s| s.start_tick <= tick);
                let seg = if idx == 0 {
                    &self.segments[0]
                } else {
                    &self.segments[idx - 1]
                };
                let dt_ticks = tick.saturating_sub(seg.start_tick) as f64;
                let dt_ms = (dt_ticks * seg.us_per_quarter as f64) / (tpq as f64 * 1000.0);
                seg.start_ms + dt_ms
            }
        }
    }
}

struct ParsedRawTrack {
    track_number: usize,
    name: Option<String>,
    instrument: Option<String>,
    first_program: Option<u8>,
    channel_programs: HashMap<u8, u8>,
    notes: Vec<RawNote>,
    lyrics: Vec<RawLyric>,
    tempo_events: Vec<TempoEvent>,
}

pub fn parse_midi_bytes(bytes: &[u8], path: PathBuf) -> Result<ParsedMidi> {
    if bytes.len() < 14 {
        bail!("File is too small to be a valid Standard MIDI file.");
    }
    if &bytes[0..4] != b"MThd" {
        bail!("Invalid MIDI header: expected 'MThd' magic bytes.");
    }
    let header_len = read_u32_be(bytes, 4)? as usize;
    if header_len < 6 {
        bail!("Invalid MIDI header length ({header_len}).");
    }
    let header_end = 8usize
        .checked_add(header_len)
        .context("MIDI header length overflow")?;
    if bytes.len() < header_end {
        bail!("MIDI header is truncated.");
    }

    let format = read_u16_be(bytes, 8)?;
    if format > 2 {
        bail!("Unsupported SMF format {format} (expected 0, 1, or 2).");
    }
    let _declared_tracks = read_u16_be(bytes, 10)? as usize;
    let raw_division = read_u16_be(bytes, 12)?;
    let division = parse_division(raw_division)?;

    let mut pos = header_end;
    let mut raw_tracks = Vec::new();
    let mut track_counter = 0usize;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_len = read_u32_be(bytes, pos + 4)? as usize;
        pos += 8;
        let remaining = bytes.len().saturating_sub(pos);
        let actual_len = chunk_len.min(remaining);
        let chunk_data = &bytes[pos..pos + actual_len];
        pos += actual_len;

        if chunk_id == b"MTrk" {
            track_counter += 1;
            raw_tracks.push(parse_track_chunk(chunk_data, track_counter)?);
        }
    }

    if raw_tracks.is_empty() {
        bail!("MIDI file contains no track chunks.");
    }

    let raw_track_count = raw_tracks.len();
    let global_tempo_map = if format != 2 {
        let mut all_tempos = Vec::new();
        for t in &raw_tracks {
            all_tempos.extend(t.tempo_events.iter().cloned());
        }
        Some(TempoMap::from_events(division, all_tempos))
    } else {
        None
    };

    let mut initial_bpm = global_tempo_map.as_ref().and_then(|m| m.initial_bpm);
    let mut has_tempo_changes = global_tempo_map
        .as_ref()
        .is_some_and(|m| m.has_tempo_changes);

    let tpq_hint = match division {
        TimeDivision::Metrical { tpq } => tpq as u64,
        TimeDivision::Smpte { ticks_per_sec } => (ticks_per_sec * 0.5).round() as u64,
    };

    let mut final_tracks: Vec<MidiTrack> = Vec::new();

    for mut rt in raw_tracks {
        if rt.notes.is_empty() {
            continue;
        }
        let local_map;
        let tempo_map = if let Some(ref gm) = global_tempo_map {
            gm
        } else {
            local_map = TempoMap::from_events(division, rt.tempo_events.clone());
            if initial_bpm.is_none() {
                initial_bpm = local_map.initial_bpm;
            }
            has_tempo_changes |= local_map.has_tempo_changes;
            &local_map
        };

        attach_lyrics(&mut rt.notes, &rt.lyrics, tpq_hint);

        let distinct_channels: BTreeSet<u8> = rt.notes.iter().map(|n| n.channel).collect();
        let should_split_format0 = format == 0 && raw_track_count == 1 && distinct_channels.len() > 1;

        if should_split_format0 {
            for ch in distinct_channels {
                let ch_notes: Vec<MidiNote> = rt
                    .notes
                    .iter()
                    .filter(|n| n.channel == ch)
                    .map(|n| raw_note_to_midi(n, tempo_map))
                    .collect();
                if ch_notes.is_empty() {
                    continue;
                }
                let program = rt.channel_programs.get(&ch).copied();
                final_tracks.push(build_midi_track(
                    rt.track_number,
                    Some(ch),
                    None,
                    None,
                    program,
                    ch_notes,
                ));
            }
        } else {
            let midi_notes: Vec<MidiNote> = rt
                .notes
                .iter()
                .map(|n| raw_note_to_midi(n, tempo_map))
                .collect();
            let single_prog = rt.first_program.or_else(|| {
                if distinct_channels.len() == 1 {
                    let ch = *distinct_channels.iter().next().unwrap();
                    rt.channel_programs.get(&ch).copied()
                } else {
                    None
                }
            });
            final_tracks.push(build_midi_track(
                rt.track_number,
                None,
                rt.name,
                rt.instrument,
                single_prog,
                midi_notes,
            ));
        }
    }

    for (idx, track) in final_tracks.iter_mut().enumerate() {
        track.id = idx;
    }

    let duration_ms = final_tracks
        .iter()
        .map(|t| t.last_offset_ms)
        .max()
        .unwrap_or(0);

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("midi.mid")
        .to_string();

    Ok(ParsedMidi {
        path,
        file_name,
        format,
        raw_track_count,
        initial_bpm,
        has_tempo_changes,
        duration_ms,
        tracks: final_tracks,
    })
}

fn parse_division(raw: u16) -> Result<TimeDivision> {
    if raw & 0x8000 == 0 {
        if raw == 0 {
            bail!("MIDI time division (ticks per quarter note) cannot be zero.");
        }
        Ok(TimeDivision::Metrical { tpq: raw })
    } else {
        let neg_fps = ((raw >> 8) as u8) as i8;
        let fps = match neg_fps {
            -24 => 24.0,
            -25 => 25.0,
            -29 => 29.97,
            -30 => 30.0,
            _ => (-(neg_fps as i16)).max(1) as f64,
        };
        let ticks_per_frame = (raw & 0x00FF) as f64;
        if ticks_per_frame <= 0.0 {
            bail!("MIDI SMPTE ticks per frame cannot be zero.");
        }
        Ok(TimeDivision::Smpte {
            ticks_per_sec: fps * ticks_per_frame,
        })
    }
}

fn parse_track_chunk(data: &[u8], track_number: usize) -> Result<ParsedRawTrack> {
    let mut cursor = 0usize;
    let mut abs_tick = 0u64;
    let mut running_status: Option<u8> = None;

    let mut name: Option<String> = None;
    let mut instrument: Option<String> = None;
    let mut first_program: Option<u8> = None;
    let mut channel_programs: HashMap<u8, u8> = HashMap::new();
    let mut active: HashMap<(u8, u8), VecDeque<(u64, u8)>> = HashMap::new();
    let mut notes: Vec<RawNote> = Vec::new();
    let mut lyrics: Vec<RawLyric> = Vec::new();
    let mut tempo_events: Vec<TempoEvent> = Vec::new();

    while cursor < data.len() {
        let Some(delta) = read_vlq(data, &mut cursor) else {
            break;
        };
        abs_tick = abs_tick.saturating_add(delta);
        if cursor >= data.len() {
            break;
        }

        let peek = data[cursor];
        let status = if peek & 0x80 != 0 {
            cursor += 1;
            if peek < 0xF0 {
                running_status = Some(peek);
            } else if peek <= 0xF7 || peek == 0xFF {
                running_status = None;
            }
            peek
        } else if let Some(rs) = running_status {
            rs
        } else {
            // Unexpected data byte without running status; stop gracefully.
            break;
        };

        if status == 0xFF {
            if cursor >= data.len() {
                break;
            }
            let meta_type = data[cursor];
            cursor += 1;
            let Some(meta_len_u64) = read_vlq(data, &mut cursor) else {
                break;
            };
            let meta_len = (meta_len_u64 as usize).min(data.len().saturating_sub(cursor));
            let payload = &data[cursor..cursor + meta_len];
            cursor += meta_len;

            match meta_type {
                0x03 => {
                    if name.is_none() {
                        let text = decode_midi_text(payload);
                        if !text.is_empty() {
                            name = Some(text);
                        }
                    }
                }
                0x04 => {
                    if instrument.is_none() {
                        let text = decode_midi_text(payload);
                        if !text.is_empty() {
                            instrument = Some(text);
                        }
                    }
                }
                0x05 => {
                    let text = decode_midi_text(payload);
                    if !text.is_empty() {
                        lyrics.push(RawLyric {
                            tick: abs_tick,
                            text,
                        });
                    }
                }
                0x2F => {
                    break;
                }
                0x51 if payload.len() == 3 => {
                    let us = ((payload[0] as u32) << 16)
                        | ((payload[1] as u32) << 8)
                        | (payload[2] as u32);
                    if us > 0 {
                        tempo_events.push(TempoEvent {
                            tick: abs_tick,
                            us_per_quarter: us,
                        });
                    }
                }
                _ => {}
            }
        } else if status == 0xF0 || status == 0xF7 {
            let Some(sysex_len_u64) = read_vlq(data, &mut cursor) else {
                break;
            };
            let sysex_len = (sysex_len_u64 as usize).min(data.len().saturating_sub(cursor));
            cursor += sysex_len;
        } else if status >= 0xF8 {
            // System real-time message (0 bytes, does not clear running status).
        } else {
            let msg_type = status & 0xF0;
            let channel = status & 0x0F;
            let data_len = match msg_type {
                0xC0 | 0xD0 => 1usize,
                _ => 2usize,
            };
            if cursor + data_len > data.len() {
                break;
            }
            let d1 = data[cursor];
            let d2 = if data_len == 2 { data[cursor + 1] } else { 0 };
            cursor += data_len;

            match msg_type {
                0x90 if d2 > 0 => {
                    let pitch = d1 & 0x7F;
                    active
                        .entry((channel, pitch))
                        .or_default()
                        .push_back((abs_tick, d2));
                }
                0x80 | 0x90 => {
                    // 0x80 Note Off, or 0x90 Note On with velocity 0
                    let pitch = d1 & 0x7F;
                    if let Some(queue) = active.get_mut(&(channel, pitch))
                        && let Some((onset_tick, velocity)) = queue.pop_front()
                    {
                        notes.push(RawNote {
                            onset_tick,
                            offset_tick: abs_tick.max(onset_tick),
                            pitch,
                            velocity,
                            channel,
                            lyric: None,
                        });
                    }
                }
                0xC0 => {
                    let prog = d1 & 0x7F;
                    if first_program.is_none() {
                        first_program = Some(prog);
                    }
                    channel_programs.entry(channel).or_insert(prog);
                }
                _ => {}
            }
        }
    }

    // Close any lingering unclosed notes at the track's final tick.
    for ((channel, pitch), mut queue) in active {
        while let Some((onset_tick, velocity)) = queue.pop_front() {
            notes.push(RawNote {
                onset_tick,
                offset_tick: abs_tick.max(onset_tick),
                pitch,
                velocity,
                channel,
                lyric: None,
            });
        }
    }

    Ok(ParsedRawTrack {
        track_number,
        name,
        instrument,
        first_program,
        channel_programs,
        notes,
        lyrics,
        tempo_events,
    })
}

fn attach_lyrics(notes: &mut [RawNote], lyrics: &[RawLyric], tpq: u64) {
    if notes.is_empty() || lyrics.is_empty() {
        return;
    }
    notes.sort_by_key(|n| (n.onset_tick, n.pitch, n.offset_tick));
    let mut sorted_lyrics = lyrics.to_vec();
    sorted_lyrics.sort_by_key(|l| l.tick);

    let tolerance = (tpq / 16).max(1);
    for lyr in sorted_lyrics {
        // Prefer an exact tick match without a lyric yet.
        if let Some(note) = notes
            .iter_mut()
            .find(|n| n.onset_tick == lyr.tick && n.lyric.is_none())
        {
            note.lyric = Some(lyr.text);
            continue;
        }
        // Fallback to nearest note without a lyric within tolerance.
        let mut best_idx: Option<usize> = None;
        let mut best_dist = u64::MAX;
        for (idx, note) in notes.iter().enumerate() {
            if note.lyric.is_some() {
                continue;
            }
            let dist = note.onset_tick.abs_diff(lyr.tick);
            if dist <= tolerance && dist < best_dist {
                best_dist = dist;
                best_idx = Some(idx);
            }
        }
        if let Some(idx) = best_idx {
            notes[idx].lyric = Some(lyr.text);
        }
    }
}

fn raw_note_to_midi(raw: &RawNote, tempo_map: &TempoMap) -> MidiNote {
    let onset_f = tempo_map.tick_to_ms(raw.onset_tick).max(0.0);
    let offset_f = tempo_map.tick_to_ms(raw.offset_tick).max(onset_f);
    let onset_ms = onset_f.round().min(i32::MAX as f64) as i32;
    let raw_offset_ms = offset_f.round().min(i32::MAX as f64) as i32;
    let offset_ms = raw_offset_ms.max(onset_ms.saturating_add(MIN_NOTE_DURATION_MS));
    MidiNote {
        onset_ms,
        offset_ms,
        pitch: (raw.pitch as i32).clamp(0, 127),
        velocity: raw.velocity,
        channel: raw.channel,
        lyric: raw.lyric.clone(),
    }
}

fn build_midi_track(
    track_number: usize,
    split_channel: Option<u8>,
    name: Option<String>,
    instrument: Option<String>,
    program: Option<u8>,
    mut notes: Vec<MidiNote>,
) -> MidiTrack {
    notes.sort_by_key(|n| (n.onset_ms, n.pitch, n.offset_ms));
    let channels_set: BTreeSet<u8> = notes.iter().map(|n| n.channel).collect();
    let channels: Vec<u8> = channels_set.into_iter().collect();
    let is_percussion = !channels.is_empty() && channels.iter().all(|&ch| ch == 9);
    let min_pitch = notes.iter().map(|n| n.pitch).min().unwrap_or(60);
    let max_pitch = notes.iter().map(|n| n.pitch).max().unwrap_or(60);
    let first_onset_ms = notes.iter().map(|n| n.onset_ms).min().unwrap_or(0);
    let last_offset_ms = notes.iter().map(|n| n.offset_ms).max().unwrap_or(0);
    let lyric_count = notes.iter().filter(|n| n.lyric.is_some()).count();

    MidiTrack {
        id: 0,
        track_number,
        split_channel,
        name,
        instrument,
        program,
        channels,
        is_percussion,
        notes,
        min_pitch,
        max_pitch,
        first_onset_ms,
        last_offset_ms,
        lyric_count,
    }
}

fn decode_midi_text(bytes: &[u8]) -> String {
    let raw = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    };
    raw.replace('\0', "")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn read_u16_be(bytes: &[u8], offset: usize) -> Result<u16> {
    let slice = bytes
        .get(offset..offset + 2)
        .context("Unexpected EOF reading u16")?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Result<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .context("Unexpected EOF reading u32")?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_vlq(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    for _ in 0..4 {
        let byte = *data.get(*cursor)?;
        *cursor += 1;
        val = (val << 7) | ((byte & 0x7F) as u64);
        if byte & 0x80 == 0 {
            return Some(val);
        }
    }
    Some(val)
}

pub fn gm_program_name(program: u8) -> &'static str {
    const NAMES: [&str; 128] = [
        "Acoustic Grand Piano",
        "Bright Acoustic Piano",
        "Electric Grand Piano",
        "Honky-tonk Piano",
        "Electric Piano 1",
        "Electric Piano 2",
        "Harpsichord",
        "Clavinet",
        "Celesta",
        "Glockenspiel",
        "Music Box",
        "Vibraphone",
        "Marimba",
        "Xylophone",
        "Tubular Bells",
        "Dulcimer",
        "Drawbar Organ",
        "Percussive Organ",
        "Rock Organ",
        "Church Organ",
        "Reed Organ",
        "Accordion",
        "Harmonica",
        "Tango Accordion",
        "Acoustic Guitar (nylon)",
        "Acoustic Guitar (steel)",
        "Electric Guitar (jazz)",
        "Electric Guitar (clean)",
        "Electric Guitar (muted)",
        "Overdriven Guitar",
        "Distortion Guitar",
        "Guitar Harmonics",
        "Acoustic Bass",
        "Electric Bass (finger)",
        "Electric Bass (pick)",
        "Fretless Bass",
        "Slap Bass 1",
        "Slap Bass 2",
        "Synth Bass 1",
        "Synth Bass 2",
        "Violin",
        "Viola",
        "Cello",
        "Contrabass",
        "Tremolo Strings",
        "Pizzicato Strings",
        "Orchestral Harp",
        "Timpani",
        "String Ensemble 1",
        "String Ensemble 2",
        "Synth Strings 1",
        "Synth Strings 2",
        "Choir Aahs",
        "Voice Oohs",
        "Synth Voice",
        "Orchestra Hit",
        "Trumpet",
        "Trombone",
        "Tuba",
        "Muted Trumpet",
        "French Horn",
        "Brass Section",
        "Synth Brass 1",
        "Synth Brass 2",
        "Soprano Sax",
        "Alto Sax",
        "Tenor Sax",
        "Baritone Sax",
        "Oboe",
        "English Horn",
        "Bassoon",
        "Clarinet",
        "Piccolo",
        "Flute",
        "Recorder",
        "Pan Flute",
        "Blown Bottle",
        "Shakuhachi",
        "Whistle",
        "Ocarina",
        "Lead 1 (square)",
        "Lead 2 (sawtooth)",
        "Lead 3 (calliope)",
        "Lead 4 (chiff)",
        "Lead 5 (charang)",
        "Lead 6 (voice)",
        "Lead 7 (fifths)",
        "Lead 8 (bass + lead)",
        "Pad 1 (new age)",
        "Pad 2 (warm)",
        "Pad 3 (polysynth)",
        "Pad 4 (choir)",
        "Pad 5 (bowed)",
        "Pad 6 (metallic)",
        "Pad 7 (halo)",
        "Pad 8 (sweep)",
        "FX 1 (rain)",
        "FX 2 (soundtrack)",
        "FX 3 (crystal)",
        "FX 4 (atmosphere)",
        "FX 5 (brightness)",
        "FX 6 (goblins)",
        "FX 7 (echoes)",
        "FX 8 (sci-fi)",
        "Sitar",
        "Banjo",
        "Shamisen",
        "Koto",
        "Kalimba",
        "Bagpipe",
        "Fiddle",
        "Shanai",
        "Tinkle Bell",
        "Agogo",
        "Steel Drums",
        "Woodblock",
        "Taiko Drum",
        "Melodic Tom",
        "Synth Drum",
        "Reverse Cymbal",
        "Guitar Fret Noise",
        "Breath Noise",
        "Seashore",
        "Bird Tweet",
        "Telephone Ring",
        "Helicopter",
        "Applause",
        "Gunshot",
    ];
    NAMES[program as usize & 0x7F]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_vlq(out: &mut Vec<u8>, mut v: u32) {
        let mut buf = [0u8; 4];
        let mut len = 0;
        buf[len] = (v & 0x7F) as u8;
        len += 1;
        v >>= 7;
        while v > 0 {
            buf[len] = ((v & 0x7F) as u8) | 0x80;
            len += 1;
            v >>= 7;
        }
        for i in (0..len).rev() {
            out.push(buf[i]);
        }
    }

    fn meta_event(out: &mut Vec<u8>, delta: u32, meta_type: u8, payload: &[u8]) {
        push_vlq(out, delta);
        out.push(0xFF);
        out.push(meta_type);
        push_vlq(out, payload.len() as u32);
        out.extend_from_slice(payload);
    }

    fn tempo_event(out: &mut Vec<u8>, delta: u32, us_per_quarter: u32) {
        let bytes = [
            ((us_per_quarter >> 16) & 0xFF) as u8,
            ((us_per_quarter >> 8) & 0xFF) as u8,
            (us_per_quarter & 0xFF) as u8,
        ];
        meta_event(out, delta, 0x51, &bytes);
    }

    fn end_of_track(out: &mut Vec<u8>, delta: u32) {
        meta_event(out, delta, 0x2F, &[]);
    }

    fn build_smf(format: u16, tpq: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
        out.extend_from_slice(&tpq.to_be_bytes());
        for t in tracks {
            out.extend_from_slice(b"MTrk");
            out.extend_from_slice(&(t.len() as u32).to_be_bytes());
            out.extend_from_slice(t);
        }
        out
    }

    #[test]
    fn parses_format1_multitrack_with_tempo_change() {
        // Track 0: tempo map — 120 BPM (500_000 us) at tick 0, 60 BPM (1_000_000 us) at tick 480
        let mut tempo_trk = Vec::new();
        meta_event(&mut tempo_trk, 0, 0x03, b"Tempo");
        tempo_event(&mut tempo_trk, 0, 500_000);
        tempo_event(&mut tempo_trk, 480, 1_000_000);
        end_of_track(&mut tempo_trk, 0);

        // Track 1: Lead Melody — C4 from 0..480 (0..500ms), E4 from 480..960 (500..1500ms)
        let mut melody = Vec::new();
        meta_event(&mut melody, 0, 0x03, b"Lead Vocal");
        meta_event(&mut melody, 0, 0x04, b"Voice");
        melody.extend_from_slice(&[0x00, 0xC0, 52]); // Choir Aahs
        melody.extend_from_slice(&[0x00, 0x90, 60, 100]);
        push_vlq(&mut melody, 480);
        melody.extend_from_slice(&[0x80, 60, 0]);
        melody.extend_from_slice(&[0x00, 0x90, 64, 90]);
        push_vlq(&mut melody, 480);
        melody.extend_from_slice(&[0x80, 64, 0]);
        end_of_track(&mut melody, 0);

        // Track 2: Bass — C2 from 0..480
        let mut bass = Vec::new();
        bass.extend_from_slice(&[0x00, 0xC1, 33]); // Electric Bass (finger)
        bass.extend_from_slice(&[0x00, 0x91, 36, 110]);
        push_vlq(&mut bass, 480);
        bass.extend_from_slice(&[0x91, 36, 0]); // Note-On vel=0 as Note-Off
        end_of_track(&mut bass, 0);

        let bytes = build_smf(1, 480, &[tempo_trk, melody, bass]);
        let parsed = parse_midi_bytes(&bytes, PathBuf::from("test.mid")).unwrap();

        assert_eq!(parsed.format, 1);
        assert_eq!(parsed.raw_track_count, 3);
        assert_eq!(parsed.initial_bpm, Some(120));
        assert!(parsed.has_tempo_changes);
        assert_eq!(parsed.tracks.len(), 2); // Tempo-only track filtered out

        let t0 = &parsed.tracks[0];
        assert_eq!(t0.display_name(), "Lead Vocal");
        assert_eq!(t0.instrument.as_deref(), Some("Voice"));
        assert_eq!(t0.program, Some(52));
        assert_eq!(t0.channel_summary(), "Ch 1");
        assert_eq!(t0.min_pitch, 60);
        assert_eq!(t0.max_pitch, 64);
        assert_eq!(t0.notes.len(), 2);
        assert_eq!(t0.notes[0].onset_ms, 0);
        assert_eq!(t0.notes[0].offset_ms, 500);
        assert_eq!(t0.notes[1].onset_ms, 500);
        assert_eq!(t0.notes[1].offset_ms, 1500);

        let t1 = &parsed.tracks[1];
        assert_eq!(t1.display_name(), "Electric Bass (finger)");
        assert_eq!(t1.channel_summary(), "Ch 2");
        assert_eq!(t1.notes.len(), 1);
        assert_eq!(t1.notes[0].offset_ms, 500);
        assert_eq!(parsed.duration_ms, 1500);
    }

    #[test]
    fn splits_format0_multichannel_and_detects_percussion() {
        let mut trk = Vec::new();
        tempo_event(&mut trk, 0, 500_000);
        trk.extend_from_slice(&[0x00, 0xC0, 0]); // Piano on ch 0
        trk.extend_from_slice(&[0x00, 0x90, 60, 100]);
        trk.extend_from_slice(&[0x00, 0x99, 36, 120]); // Kick on ch 9 (Drums)
        push_vlq(&mut trk, 240);
        trk.extend_from_slice(&[0x80, 60, 0]);
        trk.extend_from_slice(&[0x00, 0x89, 36, 0]);
        end_of_track(&mut trk, 0);

        let bytes = build_smf(0, 480, &[trk]);
        let parsed = parse_midi_bytes(&bytes, PathBuf::from("fmt0.mid")).unwrap();

        assert_eq!(parsed.format, 0);
        assert_eq!(parsed.tracks.len(), 2);
        assert_eq!(parsed.tracks[0].split_channel, Some(0));
        assert!(!parsed.tracks[0].is_percussion);
        assert_eq!(parsed.tracks[0].display_name(), "Acoustic Grand Piano");

        assert_eq!(parsed.tracks[1].split_channel, Some(9));
        assert!(parsed.tracks[1].is_percussion);
        assert_eq!(parsed.tracks[1].display_name(), "Drums / Percussion");
        assert_eq!(parsed.tracks[1].channel_summary(), "Ch 10 (Drums)");
        assert_eq!(parsed.recommended_track_id(), Some(parsed.tracks[0].id));
    }

    #[test]
    fn handles_running_status_overlapping_notes_and_unclosed_notes() {
        let mut trk = Vec::new();
        // Running status Note-On C4 twice (overlapping), then one Note-Off, then unclosed D4
        trk.extend_from_slice(&[0x00, 0x90, 60, 100]); // onset 0
        push_vlq(&mut trk, 120);
        trk.extend_from_slice(&[60, 80]); // running status onset 120
        push_vlq(&mut trk, 120);
        trk.extend_from_slice(&[60, 0]); // running status Note-Off (closes first at 240)
        push_vlq(&mut trk, 120);
        trk.extend_from_slice(&[62, 90]); // unclosed D4 at 360
        end_of_track(&mut trk, 240); // track ends at 600

        let bytes = build_smf(1, 480, &[trk]); // 480 tpq at 120 BPM => 120 ticks = 125ms
        let parsed = parse_midi_bytes(&bytes, PathBuf::from("rs.mid")).unwrap();
        assert_eq!(parsed.tracks.len(), 1);
        let notes = &parsed.tracks[0].notes;
        assert_eq!(notes.len(), 3);
        // First C4: 0..240 ticks (0..250ms)
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[0].onset_ms, 0);
        assert_eq!(notes[0].offset_ms, 250);
        assert_eq!(notes[0].velocity, 100);
        // Second C4: 120..600 ticks (125..625ms)
        assert_eq!(notes[1].pitch, 60);
        assert_eq!(notes[1].onset_ms, 125);
        assert_eq!(notes[1].offset_ms, 625);
        assert_eq!(notes[1].velocity, 80);
        // Unclosed D4: 360..600 ticks (375..625ms)
        assert_eq!(notes[2].pitch, 62);
        assert_eq!(notes[2].onset_ms, 375);
        assert_eq!(notes[2].offset_ms, 625);
    }

    #[test]
    fn attaches_lyrics_and_respects_import_options() {
        let mut trk = Vec::new();
        meta_event(&mut trk, 0, 0x03, b"Vocals");
        // Leading silence of 480 ticks (500ms at 120 BPM)
        meta_event(&mut trk, 480, 0x05, b"Hel-\r\n");
        trk.extend_from_slice(&[0x00, 0x90, 60, 100]);
        push_vlq(&mut trk, 235);
        trk.extend_from_slice(&[0x80, 60, 0]);
        // Slightly early lyric within tolerance (tpq/16 = 30 ticks)
        meta_event(&mut trk, 5, 0x05, b"lo");
        trk.extend_from_slice(&[0x0A, 0x90, 64, 100]); // tick 730, delta 10 from lyric at 720
        push_vlq(&mut trk, 240);
        trk.extend_from_slice(&[0x80, 64, 0]);
        end_of_track(&mut trk, 0);

        let bytes = build_smf(1, 480, &[trk]);
        let parsed = parse_midi_bytes(&bytes, PathBuf::from("lyrics.mid")).unwrap();
        let t = &parsed.tracks[0];
        assert_eq!(t.lyric_count, 2);
        assert_eq!(t.notes[0].lyric.as_deref(), Some("Hel-"));
        assert_eq!(t.notes[1].lyric.as_deref(), Some("lo"));

        let mut selected = HashSet::new();
        selected.insert(t.id);

        // Trim silence + transpose +12 + keep lyrics + quantize quarter
        let imported = parsed.build_import_notes(
            &selected,
            &MidiImportOptions {
                mode: MidiImportMode::Replace,
                offset_ms: 0,
                trim_leading_silence: true,
                transpose_semitones: 12,
                import_lyrics: true,
                quantize_snap: Some(SnapDivision::Quarter),
                apply_midi_bpm: false,
            },
            120,
        );
        assert_eq!(imported.len(), 2);
        assert_eq!(imported[0].onset_ms, 0);
        assert_eq!(imported[0].pitch, 72);
        assert_eq!(imported[0].lyric.as_deref(), Some("Hel-"));
        assert_eq!(imported[1].pitch, 76);
        assert_eq!(imported[1].lyric.as_deref(), Some("lo"));

        // Negative offset drops first note and strips lyrics, clamps extreme pitch
        let shifted = parsed.build_import_notes(
            &selected,
            &MidiImportOptions {
                mode: MidiImportMode::Merge,
                offset_ms: -750,
                trim_leading_silence: false,
                transpose_semitones: 100,
                import_lyrics: false,
                quantize_snap: None,
                apply_midi_bpm: false,
            },
            120,
        );
        assert_eq!(shifted.len(), 1);
        assert_eq!(shifted[0].onset_ms, 10); // 760 - 750 = 10
        assert_eq!(shifted[0].pitch, 127); // clamped
        assert_eq!(shifted[0].lyric, None);
    }

    #[test]
    fn rejects_invalid_headers_and_handles_noteless_midi() {
        assert!(parse_midi_bytes(b"RIFF1234", PathBuf::from("bad.mid")).is_err());
        assert!(parse_midi_bytes(b"MThd\x00\x00\x00\x06\x00\x01\x00\x00", PathBuf::from("short.mid")).is_err());

        let mut empty_trk = Vec::new();
        tempo_event(&mut empty_trk, 0, 500_000);
        end_of_track(&mut empty_trk, 0);
        let bytes = build_smf(1, 480, &[empty_trk]);
        let parsed = parse_midi_bytes(&bytes, PathBuf::from("empty.mid")).unwrap();
        assert!(parsed.tracks.is_empty());
        assert_eq!(parsed.recommended_track_id(), None);
        assert_eq!(parsed.initial_bpm, Some(120));
    }
}
