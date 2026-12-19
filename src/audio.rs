use crate::level::EditorNote;
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use std::f64::consts::TAU;
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use symphonia::core::audio::AudioSpec;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

pub const PEAK_BUCKET_MS: f64 = 5.0;
const PREVIEW_VOICES: usize = 16;

#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub samples_stereo: Vec<f32>,
    pub duration_ms: u64,
    pub waveform_peaks: Vec<f32>,
    pub peak_bucket_ms: f64,
}

impl DecodedAudio {
    pub fn total_frames(&self) -> usize {
        self.samples_stereo.len() / 2
    }
}

pub fn decode_audio_file(path: &Path) -> Result<DecodedAudio> {
    decode_audio_file_with_progress(path, None, None)
}

pub fn decode_audio_file_with_progress(
    path: &Path,
    progress_permille: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
) -> Result<DecodedAudio> {
    let file = File::open(path)
        .with_context(|| format!("Failed to open audio file '{}'", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .with_context(|| format!("Failed to probe audio container '{}'", path.display()))?;

    let track = format
        .default_track(TrackType::Audio)
        .context("No default audio track found in audio file")?;
    let mut track_id = track.id;
    let total_frames_hint: Option<u64> = track.num_frames;
    if let Some(prog) = progress_permille {
        if total_frames_hint.is_some_and(|n| n > 0) {
            prog.store(0, Ordering::Relaxed);
        } else {
            prog.store(u32::MAX, Ordering::Relaxed);
        }
    }
    let Some(CodecParameters::Audio(audio_params)) = &track.codec_params else {
        bail!("Audio track has no audio codec parameters");
    };
    let mut sample_rate = audio_params.sample_rate.unwrap_or(44_100);
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
        .context("Unsupported or uninitialized audio codec")?;

    let mut samples_stereo = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();

    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            bail!("Loading cancelled");
        }
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => break,
            Err(SymphoniaError::ResetRequired) => {
                if let Some(new_track) = format.default_track(TrackType::Audio) {
                    track_id = new_track.id;
                    if let Some(CodecParameters::Audio(params)) = &new_track.codec_params {
                        sample_rate = params.sample_rate.unwrap_or(sample_rate);
                        decoder = symphonia::default::get_codecs()
                            .make_audio_decoder(params, &AudioDecoderOptions::default())
                            .context("Failed to recreate audio decoder after stream reset")?;
                    }
                }
                continue;
            }
            Err(err) => return Err(err).context("Error reading audio packet"),
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(audio_buf) => {
                let spec: AudioSpec = audio_buf.spec().clone();
                if spec.rate() > 0 {
                    sample_rate = spec.rate();
                }
                let channels = spec.channels().count().max(1);
                scratch.clear();
                audio_buf.copy_to_vec_interleaved(&mut scratch);

                if channels == 1 {
                    samples_stereo.reserve(scratch.len() * 2);
                    for &s in &scratch {
                        samples_stereo.push(s);
                        samples_stereo.push(s);
                    }
                } else {
                    let frames = scratch.len() / channels;
                    samples_stereo.reserve(frames * 2);
                    for frame in scratch.chunks_exact(channels) {
                        samples_stereo.push(frame[0]);
                        samples_stereo.push(frame[1]);
                    }
                }

                if let (Some(hint), Some(prog)) = (total_frames_hint, progress_permille)
                    && hint > 0
                {
                    let pct = (((samples_stereo.len() / 2) as f64 / hint as f64).clamp(0.0, 0.99)
                        * 1000.0) as u32;
                    prog.store(pct, Ordering::Relaxed);
                }
            }
            Err(SymphoniaError::DecodeError(_)) | Err(SymphoniaError::IoError(_)) => continue,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
            }
            Err(err) => return Err(err).context("Fatal audio decode error"),
        }
    }

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        bail!("Loading cancelled");
    }

    let total_frames = samples_stereo.len() / 2;
    let duration_ms = if sample_rate > 0 {
        ((total_frames as f64 / sample_rate as f64) * 1000.0).round() as u64
    } else {
        0
    };

    let frames_per_bucket = ((sample_rate as f64 * (PEAK_BUCKET_MS / 1000.0)).round() as usize)
        .max(1);
    let mut waveform_peaks = Vec::with_capacity(total_frames / frames_per_bucket + 1);
    for chunk in samples_stereo.chunks(frames_per_bucket * 2) {
        let mut peak = 0.0f32;
        for &s in chunk {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
        waveform_peaks.push(peak.min(1.0));
    }

    if let Some(prog) = progress_permille {
        prog.store(1000, Ordering::Relaxed);
    }

    Ok(DecodedAudio {
        sample_rate,
        samples_stereo,
        duration_ms,
        waveform_peaks,
        peak_bucket_ms: PEAK_BUCKET_MS,
    })
}

#[derive(Debug, Clone)]
pub struct SynthNote {
    pub start_sample: i64,
    pub end_sample: i64,
    pub freq_hz: f64,
    pub attack_samples: i64,
    pub release_samples: i64,
    pub max_end_prefix: i64,
}

#[derive(Debug, Clone, Default)]
pub struct SynthChartSnapshot {
    pub audio_offset_ms: i32,
    pub bpm: i32,
    pub notes: Vec<SynthNote>,
    pub max_end_sample: i64,
}

pub fn midi_pitch_to_hz(pitch: i32) -> f64 {
    440.0 * 2.0f64.powf((pitch - 69) as f64 / 12.0)
}

pub fn build_synth_snapshot(
    notes: &[EditorNote],
    audio_offset_ms: i32,
    bpm: i32,
    output_sr: u32,
) -> SynthChartSnapshot {
    let sr = output_sr.max(1) as f64;
    let mut synth_notes = Vec::with_capacity(notes.len());

    for n in notes {
        let start_ms = n.onset_ms + audio_offset_ms;
        let end_ms = n.offset_ms + audio_offset_ms;
        if end_ms <= 0 || end_ms <= start_ms {
            continue;
        }
        let start_sample = ((start_ms as f64 / 1000.0) * sr).round() as i64;
        let end_sample = ((end_ms as f64 / 1000.0) * sr).round() as i64;
        if end_sample <= start_sample {
            continue;
        }
        let note_len = (end_sample - start_sample).max(1);
        let attack_samples = ((0.012 * sr) as i64).min(note_len / 3);
        let release_samples = ((0.025 * sr) as i64).min(note_len / 3);
        synth_notes.push(SynthNote {
            start_sample,
            end_sample,
            freq_hz: midi_pitch_to_hz(n.pitch),
            attack_samples,
            release_samples,
            max_end_prefix: end_sample,
        });
    }

    synth_notes.sort_by_key(|n| (n.start_sample, n.end_sample));

    let mut running_max = i64::MIN;
    for note in &mut synth_notes {
        if note.end_sample > running_max {
            running_max = note.end_sample;
        }
        note.max_end_prefix = running_max;
    }

    let max_end_sample = if running_max == i64::MIN {
        0
    } else {
        running_max
    };

    SynthChartSnapshot {
        audio_offset_ms,
        bpm: bpm.max(1),
        notes: synth_notes,
        max_end_sample,
    }
}

/// Evaluates a single note at `pos_sample` matching `LevelNoteSynthesizer.cs`.
#[inline]
pub fn eval_synth_note_sample(note: &SynthNote, pos_sample: i64, output_sr: f64) -> f32 {
    if pos_sample < note.start_sample || pos_sample >= note.end_sample {
        return 0.0;
    }

    let pos_in_note = pos_sample - note.start_sample;
    let pos_from_end = note.end_sample - pos_sample;

    let mut env = 1.0f64;
    if note.attack_samples > 0 && pos_in_note < note.attack_samples {
        env = env.min((pos_in_note + 1) as f64 / note.attack_samples as f64);
    }
    if note.release_samples > 0 && pos_from_end <= note.release_samples {
        env = env.min(pos_from_end as f64 / note.release_samples as f64);
    }

    let t = pos_in_note as f64 / output_sr;
    let decay = 0.65 + 0.35 * (-t * 2.5).exp();
    let nyquist = output_sr * 0.45;
    let freq = note.freq_hz;

    let mut wave = 0.72 * (TAU * freq * t).sin();
    if 2.0 * freq < nyquist {
        wave += 0.20 * (TAU * 2.0 * freq * t).sin();
    }
    if 3.0 * freq < nyquist {
        wave += 0.08 * (TAU * 3.0 * freq * t).sin();
    }

    (0.25 * wave * env * decay) as f32
}

#[derive(Debug, Clone, Copy, Default)]
struct PreviewVoice {
    active: bool,
    freq_hz: f64,
    age_samples: usize,
    total_samples: usize,
}

struct AudioSharedState {
    output_sample_rate: u32,
    playing: AtomicBool,
    playhead_sample: AtomicI64,
    song_duration_ms: AtomicU64,
    master_gain_bits: AtomicU32,
    master_muted: AtomicBool,
    song_gain_bits: AtomicU32,
    song_muted: AtomicBool,
    notes_gain_bits: AtomicU32,
    notes_muted: AtomicBool,
    metronome_enabled: AtomicBool,
    metronome_gain_bits: AtomicU32,
    preview_gain_bits: AtomicU32,
    audition_on_edit: AtomicBool,
    song: RwLock<Option<Arc<DecodedAudio>>>,
    chart: RwLock<Arc<SynthChartSnapshot>>,
    preview_queue: Mutex<Vec<i32>>,
}

impl AudioSharedState {
    fn new(output_sample_rate: u32) -> Self {
        Self {
            output_sample_rate,
            playing: AtomicBool::new(false),
            playhead_sample: AtomicI64::new(0),
            song_duration_ms: AtomicU64::new(0),
            master_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            master_muted: AtomicBool::new(false),
            song_gain_bits: AtomicU32::new(0.85f32.to_bits()),
            song_muted: AtomicBool::new(false),
            notes_gain_bits: AtomicU32::new(0.85f32.to_bits()),
            notes_muted: AtomicBool::new(false),
            metronome_enabled: AtomicBool::new(false),
            metronome_gain_bits: AtomicU32::new(0.55f32.to_bits()),
            preview_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            audition_on_edit: AtomicBool::new(true),
            song: RwLock::new(None),
            chart: RwLock::new(Arc::new(SynthChartSnapshot::default())),
            preview_queue: Mutex::new(Vec::with_capacity(16)),
        }
    }

    #[inline]
    fn master_gain(&self) -> f32 {
        f32::from_bits(self.master_gain_bits.load(Ordering::Relaxed))
    }

    #[inline]
    fn song_gain(&self) -> f32 {
        f32::from_bits(self.song_gain_bits.load(Ordering::Relaxed))
    }

    #[inline]
    fn notes_gain(&self) -> f32 {
        f32::from_bits(self.notes_gain_bits.load(Ordering::Relaxed))
    }

    #[inline]
    fn metronome_gain(&self) -> f32 {
        f32::from_bits(self.metronome_gain_bits.load(Ordering::Relaxed))
    }

    #[inline]
    fn preview_gain(&self) -> f32 {
        f32::from_bits(self.preview_gain_bits.load(Ordering::Relaxed))
    }
}

struct FallbackClock {
    anchor_instant: Option<Instant>,
    anchor_ms: f64,
}

impl Default for FallbackClock {
    fn default() -> Self {
        Self {
            anchor_instant: None,
            anchor_ms: 0.0,
        }
    }
}

pub struct AudioEngine {
    shared: Arc<AudioSharedState>,
    _stream: Option<Stream>,
    has_device: bool,
    fallback_clock: Mutex<FallbackClock>,
}

impl AudioEngine {
    pub fn new() -> Self {
        #[cfg(target_os = "linux")]
        ensure_pulse_cookie();

        let mut fallback_sr = 48_000u32;
        let shared_placeholder;

        let host = cpal::default_host();
        if let Some(device) = host.default_output_device()
            && let Ok(supported_config) = device.default_output_config()
        {
            let sample_format = supported_config.sample_format();
            let config: cpal::StreamConfig = supported_config.into();
            fallback_sr = config.sample_rate;
            let shared = Arc::new(AudioSharedState::new(fallback_sr));
            let channels = config.channels as usize;

            let err_fn = |err| {
                eprintln!("Audio output stream error: {err}");
            };

            let stream_result = match sample_format {
                SampleFormat::F32 => {
                    Self::build_typed_stream::<f32>(&device, &config, channels, &shared, err_fn)
                }
                SampleFormat::I16 => {
                    Self::build_typed_stream::<i16>(&device, &config, channels, &shared, err_fn)
                }
                SampleFormat::U16 => {
                    Self::build_typed_stream::<u16>(&device, &config, channels, &shared, err_fn)
                }
                SampleFormat::I32 => {
                    Self::build_typed_stream::<i32>(&device, &config, channels, &shared, err_fn)
                }
                SampleFormat::U8 => {
                    Self::build_typed_stream::<u8>(&device, &config, channels, &shared, err_fn)
                }
                _ => {
                    Self::build_typed_stream::<f32>(&device, &config, channels, &shared, err_fn)
                }
            };

            if let Ok(stream) = stream_result
                && stream.play().is_ok()
            {
                return Self {
                    shared,
                    _stream: Some(stream),
                    has_device: true,
                    fallback_clock: Mutex::new(FallbackClock::default()),
                };
            }
        }

        shared_placeholder = Arc::new(AudioSharedState::new(fallback_sr));
        Self {
            shared: shared_placeholder,
            _stream: None,
            has_device: false,
            fallback_clock: Mutex::new(FallbackClock::default()),
        }
    }

    fn build_typed_stream<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        channels: usize,
        shared: &Arc<AudioSharedState>,
        err_fn: impl FnMut(cpal::Error) + Send + 'static,
    ) -> Result<Stream, cpal::Error>
    where
        T: SizedSample + FromSample<f32>,
    {
        let state = Arc::clone(shared);
        let output_sr = config.sample_rate as f64;
        let mut preview_voices = [PreviewVoice::default(); PREVIEW_VOICES];
        let mut next_voice = 0usize;
        let preview_len = (0.28 * output_sr) as usize;
        let mut last_beat_index: Option<i64> = None;
        let mut metro_age: Option<usize> = None;
        let mut metro_freq: f64 = 800.0;
        let metro_len = (0.032 * output_sr) as usize;

        device.build_output_stream(
            *config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                // Drain preview triggers without blocking.
                if let Ok(mut queue) = state.preview_queue.try_lock() {
                    for pitch in queue.drain(..) {
                        preview_voices[next_voice] = PreviewVoice {
                            active: true,
                            freq_hz: midi_pitch_to_hz(pitch),
                            age_samples: 0,
                            total_samples: preview_len,
                        };
                        next_voice = (next_voice + 1) % PREVIEW_VOICES;
                    }
                }

                let playing = state.playing.load(Ordering::Relaxed);
                let song_guard = state.song.try_read().ok();
                let chart_guard = state.chart.try_read().ok();

                let song_opt = song_guard.as_ref().and_then(|g| g.as_ref());
                let chart_opt = chart_guard.as_ref().map(|g| g.as_ref());

                let master_gain = if state.master_muted.load(Ordering::Relaxed) {
                    0.0
                } else {
                    state.master_gain()
                };
                let song_gain = if state.song_muted.load(Ordering::Relaxed) {
                    0.0
                } else {
                    state.song_gain()
                };
                let notes_gain = if state.notes_muted.load(Ordering::Relaxed) {
                    0.0
                } else {
                    state.notes_gain()
                };
                let metro_on = state.metronome_enabled.load(Ordering::Relaxed);
                let metro_gain = state.metronome_gain();
                let preview_gain = state.preview_gain();

                let song_end_sample = song_opt
                    .map(|s| ((s.total_frames() as f64 / s.sample_rate.max(1) as f64) * output_sr).round() as i64)
                    .unwrap_or(0);
                let chart_end_sample = chart_opt
                    .map(|c| c.max_end_sample + (output_sr * 1.0) as i64)
                    .unwrap_or(0);
                let end_limit = song_end_sample.max(chart_end_sample).max((output_sr * 5.0) as i64);

                let mut playhead = state.playhead_sample.load(Ordering::Relaxed);
                if !playing {
                    last_beat_index = None;
                }

                for frame in data.chunks_mut(channels.max(1)) {
                    let mut left = 0.0f32;
                    let mut right = 0.0f32;

                    if playing {
                        // 1. Song audio with linear interpolation resampling
                        if let Some(song) = song_opt
                            && song_gain > 0.0001
                            && playhead >= 0
                        {
                            let src_pos = (playhead as f64) * (song.sample_rate as f64 / output_sr);
                            let idx0 = src_pos.floor() as usize;
                            let total_frames = song.total_frames();
                            if idx0 < total_frames {
                                let frac = (src_pos - idx0 as f64) as f32;
                                let idx1 = (idx0 + 1).min(total_frames.saturating_sub(1));
                                let l0 = song.samples_stereo[idx0 * 2];
                                let r0 = song.samples_stereo[idx0 * 2 + 1];
                                let l1 = song.samples_stereo[idx1 * 2];
                                let r1 = song.samples_stereo[idx1 * 2 + 1];
                                left += (l0 + (l1 - l0) * frac) * song_gain;
                                right += (r0 + (r1 - r0) * frac) * song_gain;
                            }
                        }

                        // 2. Synthesized chart notes
                        if let Some(chart) = chart_opt
                            && notes_gain > 0.0001
                            && !chart.notes.is_empty()
                        {
                            let hi = chart.notes.partition_point(|n| n.start_sample <= playhead);
                            let mut note_mix = 0.0f32;
                            for note in chart.notes[..hi].iter().rev() {
                                if note.max_end_prefix <= playhead {
                                    break;
                                }
                                if playhead < note.end_sample {
                                    note_mix += eval_synth_note_sample(note, playhead, output_sr);
                                }
                            }
                            let val = note_mix * notes_gain;
                            left += val;
                            right += val;
                        }

                        // 3. Metronome aligned to audioOffsetMs & BPM
                        if metro_on
                            && metro_gain > 0.0001
                            && let Some(chart) = chart_opt
                        {
                            let chart_pos_ms = (playhead as f64 / output_sr) * 1000.0
                                - chart.audio_offset_ms as f64;
                            if chart_pos_ms >= 0.0 {
                                let beat_ms = 60_000.0 / chart.bpm.max(1) as f64;
                                let beat_idx = (chart_pos_ms / beat_ms).floor() as i64;
                                if last_beat_index != Some(beat_idx) {
                                    last_beat_index = Some(beat_idx);
                                    metro_age = Some(0);
                                    metro_freq = if beat_idx.rem_euclid(4) == 0 {
                                        1200.0
                                    } else {
                                        800.0
                                    };
                                }
                            }
                        }
                        if let Some(age) = metro_age {
                            if age < metro_len {
                                let t = age as f64 / output_sr;
                                let env = (-t * 140.0).exp();
                                let click = (0.28 * (TAU * metro_freq * t).sin() * env) as f32 * metro_gain;
                                left += click;
                                right += click;
                                metro_age = Some(age + 1);
                            } else {
                                metro_age = None;
                            }
                        }

                        playhead += 1;
                        if playhead >= end_limit {
                            state.playing.store(false, Ordering::Relaxed);
                            playhead = end_limit;
                        }
                    }

                    // 4. Preview voices (play regardless of transport state)
                    let mut preview_mix = 0.0f32;
                    for v in &mut preview_voices {
                        if !v.active {
                            continue;
                        }
                        let t = v.age_samples as f64 / output_sr;
                        let attack = ((v.age_samples + 1) as f64 / (0.008 * output_sr)).min(1.0);
                        let release = ((v.total_samples - v.age_samples) as f64 / (0.06 * output_sr)).min(1.0);
                        let decay = (-t * 7.0).exp();
                        let wave = 0.72 * (TAU * v.freq_hz * t).sin()
                            + 0.20 * (TAU * 2.0 * v.freq_hz * t).sin()
                            + 0.08 * (TAU * 3.0 * v.freq_hz * t).sin();
                        preview_mix += (0.24 * wave * attack * release * decay) as f32;
                        v.age_samples += 1;
                        if v.age_samples >= v.total_samples {
                            v.active = false;
                        }
                    }
                    preview_mix *= preview_gain;
                    left += preview_mix;
                    right += preview_mix;

                    // Master volume & soft clip limiter
                    left = soft_limit(left * master_gain);
                    right = soft_limit(right * master_gain);

                    if channels == 1 {
                        frame[0] = T::from_sample((left + right) * 0.5);
                    } else {
                        frame[0] = T::from_sample(left);
                        frame[1] = T::from_sample(right);
                        for ch in frame.iter_mut().skip(2) {
                            *ch = T::from_sample(0.0);
                        }
                    }
                }

                if playing {
                    state.playhead_sample.store(playhead, Ordering::Relaxed);
                }
            },
            err_fn,
            None,
        )
    }

    pub fn has_device(&self) -> bool {
        self.has_device
    }

    pub fn load_song(&self, audio: Arc<DecodedAudio>) {
        self.shared
            .song_duration_ms
            .store(audio.duration_ms, Ordering::Relaxed);
        if let Ok(mut guard) = self.shared.song.write() {
            *guard = Some(audio);
        }
    }

    pub fn clear_song(&self) {
        self.shared.song_duration_ms.store(0, Ordering::Relaxed);
        if let Ok(mut guard) = self.shared.song.write() {
            *guard = None;
        }
    }

    pub fn update_chart(&self, notes: &[EditorNote], audio_offset_ms: i32, bpm: i32) {
        let snapshot = Arc::new(build_synth_snapshot(
            notes,
            audio_offset_ms,
            bpm,
            self.shared.output_sample_rate,
        ));
        if let Ok(mut guard) = self.shared.chart.write() {
            *guard = snapshot;
        }
    }

    pub fn play(&self) {
        if !self.has_device {
            let mut clk = self.fallback_clock.lock().unwrap();
            let cur = self.position_ms_internal(&clk);
            clk.anchor_ms = cur;
            clk.anchor_instant = Some(Instant::now());
        }
        self.shared.playing.store(true, Ordering::Relaxed);
    }

    pub fn pause(&self) {
        if !self.has_device {
            let mut clk = self.fallback_clock.lock().unwrap();
            let cur = self.position_ms_internal(&clk);
            clk.anchor_ms = cur;
            clk.anchor_instant = None;
        }
        self.shared.playing.store(false, Ordering::Relaxed);
    }

    pub fn toggle_play(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn stop(&self) {
        self.pause();
        self.seek_ms(0.0);
    }

    pub fn seek_ms(&self, ms: f64) {
        let clamped_ms = ms.max(0.0);
        let sample = ((clamped_ms / 1000.0) * self.shared.output_sample_rate as f64).round() as i64;
        self.shared.playhead_sample.store(sample, Ordering::Relaxed);
        if !self.has_device {
            let mut clk = self.fallback_clock.lock().unwrap();
            clk.anchor_ms = clamped_ms;
            if self.shared.playing.load(Ordering::Relaxed) {
                clk.anchor_instant = Some(Instant::now());
            }
        }
    }

    fn position_ms_internal(&self, clk: &FallbackClock) -> f64 {
        if let Some(inst) = clk.anchor_instant {
            clk.anchor_ms + inst.elapsed().as_secs_f64() * 1000.0
        } else {
            clk.anchor_ms
        }
    }

    pub fn position_ms(&self) -> f64 {
        if self.has_device {
            let sample = self.shared.playhead_sample.load(Ordering::Relaxed);
            (sample as f64 / self.shared.output_sample_rate as f64) * 1000.0
        } else {
            let clk = self.fallback_clock.lock().unwrap();
            self.position_ms_internal(&clk)
        }
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn song_duration_ms(&self) -> u64 {
        self.shared.song_duration_ms.load(Ordering::Relaxed)
    }

    pub fn timeline_end_ms(&self) -> f64 {
        let song_ms = self.song_duration_ms() as f64;
        let chart_ms = self
            .shared
            .chart
            .read()
            .map(|c| (c.max_end_sample as f64 / self.shared.output_sample_rate as f64) * 1000.0)
            .unwrap_or(0.0);
        song_ms.max(chart_ms + 1000.0).max(5000.0)
    }

    pub fn trigger_preview(&self, pitch: i32) {
        if !self.audition_on_edit() {
            return;
        }
        self.trigger_preview_always(pitch);
    }

    pub fn trigger_preview_always(&self, pitch: i32) {
        if !(0..=127).contains(&pitch) {
            return;
        }
        if let Ok(mut queue) = self.shared.preview_queue.lock() {
            if queue.len() < 32 {
                queue.push(pitch);
            }
        }
    }

    #[cfg(test)]
    pub fn master_gain(&self) -> f32 {
        self.shared.master_gain()
    }

    pub fn set_master_gain(&self, gain: f32) {
        self.shared
            .master_gain_bits
            .store(gain.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }

    pub fn master_muted(&self) -> bool {
        self.shared.master_muted.load(Ordering::Relaxed)
    }

    pub fn set_master_muted(&self, muted: bool) {
        self.shared.master_muted.store(muted, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn preview_gain(&self) -> f32 {
        self.shared.preview_gain()
    }

    pub fn set_preview_gain(&self, gain: f32) {
        self.shared
            .preview_gain_bits
            .store(gain.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }

    pub fn audition_on_edit(&self) -> bool {
        self.shared.audition_on_edit.load(Ordering::Relaxed)
    }

    pub fn set_audition_on_edit(&self, enabled: bool) {
        self.shared
            .audition_on_edit
            .store(enabled, Ordering::Relaxed);
    }

    pub fn song_gain(&self) -> f32 {
        self.shared.song_gain()
    }

    pub fn set_song_gain(&self, gain: f32) {
        self.shared
            .song_gain_bits
            .store(gain.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }

    pub fn song_muted(&self) -> bool {
        self.shared.song_muted.load(Ordering::Relaxed)
    }

    pub fn set_song_muted(&self, muted: bool) {
        self.shared.song_muted.store(muted, Ordering::Relaxed);
    }

    pub fn notes_gain(&self) -> f32 {
        self.shared.notes_gain()
    }

    pub fn set_notes_gain(&self, gain: f32) {
        self.shared
            .notes_gain_bits
            .store(gain.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }

    pub fn notes_muted(&self) -> bool {
        self.shared.notes_muted.load(Ordering::Relaxed)
    }

    pub fn set_notes_muted(&self, muted: bool) {
        self.shared.notes_muted.store(muted, Ordering::Relaxed);
    }

    pub fn metronome_enabled(&self) -> bool {
        self.shared.metronome_enabled.load(Ordering::Relaxed)
    }

    pub fn set_metronome_enabled(&self, enabled: bool) {
        self.shared
            .metronome_enabled
            .store(enabled, Ordering::Relaxed);
    }

    pub fn metronome_gain(&self) -> f32 {
        self.shared.metronome_gain()
    }

    pub fn set_metronome_gain(&self, gain: f32) {
        self.shared
            .metronome_gain_bits
            .store(gain.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if x.abs() <= 0.85 {
        x
    } else {
        x.tanh()
    }
}

/// Ensures a 256-byte PulseAudio cookie exists when connecting via `pulseaudio` 0.3.x.
/// WSLg's PulseAudio server rejects empty (0-byte) cookies during the AUTH handshake,
/// which otherwise causes `cpal` to fall back to ALSA.
#[cfg(target_os = "linux")]
fn ensure_pulse_cookie() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    let socket_exists = std::env::var("PULSE_SERVER")
        .ok()
        .and_then(|s| s.strip_prefix("unix:").map(PathBuf::from))
        .into_iter()
        .chain(
            std::env::var("PULSE_RUNTIME_PATH")
                .ok()
                .map(|s| PathBuf::from(s).join("pulse/native")),
        )
        .chain(
            std::env::var("XDG_RUNTIME_DIR")
                .ok()
                .map(|s| PathBuf::from(s).join("pulse/native")),
        )
        .any(|p| p.exists());

    if !socket_exists {
        return;
    }

    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };

    let has_valid_cookie = std::env::var_os("PULSE_COOKIE")
        .map(PathBuf::from)
        .into_iter()
        .chain(std::iter::once(home.join(".config/pulse/cookie")))
        .chain(std::iter::once(home.join(".pulse-cookie")))
        .any(|p| fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() >= 256));

    if has_valid_cookie {
        return;
    }

    let cookie_path = home.join(".config/pulse/cookie");
    if let Some(parent) = cookie_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::write(&cookie_path, [0u8; 256]).is_ok() {
        let _ = fs::set_permissions(&cookie_path, fs::Permissions::from_mode(0o600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn synth_snapshot_respects_audio_offset_and_prefix_max() {
        let notes = vec![
            EditorNote {
                uid: 1,
                onset_ms: 1000,
                offset_ms: 1500,
                pitch: 60,
                lyric: None,
            },
            EditorNote {
                uid: 2,
                onset_ms: 1100,
                offset_ms: 1200,
                pitch: 64,
                lyric: None,
            },
        ];
        let snap = build_synth_snapshot(&notes, -200, 120, 44_100);
        assert_eq!(snap.notes.len(), 2);
        // 1000 - 200 = 800ms => 35280 samples
        assert_eq!(snap.notes[0].start_sample, 35_280);
        assert_eq!(snap.notes[0].end_sample, 57_330); // 1300ms
        assert_eq!(snap.notes[1].max_end_prefix, 57_330);

        let val = eval_synth_note_sample(&snap.notes[0], 35_500, 44_100.0);
        assert!(val.abs() > 0.0001);
        assert_eq!(eval_synth_note_sample(&snap.notes[0], 35_000, 44_100.0), 0.0);
    }

    #[test]
    fn decodes_real_smtgame_ogg_if_present() {
        let ogg_path = Path::new(r"c:\Users\basvt\Documents\SMTGame\levels\test-level\song.ogg");
        if ogg_path.exists() {
            let progress = AtomicU32::new(0);
            let cancel = AtomicBool::new(false);
            let decoded =
                decode_audio_file_with_progress(ogg_path, Some(&progress), Some(&cancel))
                    .expect("should decode test-level song.ogg");
            assert!(decoded.sample_rate > 0);
            assert!(!decoded.samples_stereo.is_empty());
            assert!(decoded.duration_ms > 1000);
            assert!(!decoded.waveform_peaks.is_empty());
            assert_eq!(progress.load(Ordering::Relaxed), 1000);

            cancel.store(true, Ordering::Relaxed);
            let cancelled =
                decode_audio_file_with_progress(ogg_path, Some(&progress), Some(&cancel));
            assert!(cancelled.is_err());
        }
    }

    #[test]
    fn master_and_preview_gain_clamping_and_audition_toggle() {
        let shared = Arc::new(AudioSharedState::new(48_000));
        let engine = AudioEngine {
            shared: Arc::clone(&shared),
            _stream: None,
            has_device: false,
            fallback_clock: Mutex::new(FallbackClock::default()),
        };

        assert!((engine.master_gain() - 1.0).abs() < f32::EPSILON);
        assert!(!engine.master_muted());
        assert!((engine.preview_gain() - 1.0).abs() < f32::EPSILON);
        assert!(engine.audition_on_edit());

        engine.set_master_gain(2.5);
        assert!((engine.master_gain() - 1.5).abs() < f32::EPSILON);
        engine.set_master_gain(-0.5);
        assert!((engine.master_gain() - 0.0).abs() < f32::EPSILON);
        engine.set_master_muted(true);
        assert!(engine.master_muted());

        engine.set_preview_gain(2.0);
        assert!((engine.preview_gain() - 1.5).abs() < f32::EPSILON);
        engine.set_preview_gain(-1.0);
        assert!((engine.preview_gain() - 0.0).abs() < f32::EPSILON);

        // With audition_on_edit disabled, trigger_preview skips while trigger_preview_always queues.
        engine.set_audition_on_edit(false);
        engine.trigger_preview(60);
        assert!(shared.preview_queue.lock().unwrap().is_empty());

        engine.trigger_preview_always(72);
        assert_eq!(shared.preview_queue.lock().unwrap().as_slice(), &[72]);

        // Out-of-range pitches are ignored even with trigger_preview_always.
        engine.trigger_preview_always(200);
        assert_eq!(shared.preview_queue.lock().unwrap().as_slice(), &[72]);

        engine.set_audition_on_edit(true);
        engine.trigger_preview(64);
        assert_eq!(shared.preview_queue.lock().unwrap().as_slice(), &[72, 64]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn audio_engine_initializes_pulseaudio_on_wslg() {
        if Path::new("/mnt/wslg/PulseServer").exists() {
            let engine = AudioEngine::new();
            assert!(
                engine.has_device(),
                "expected AudioEngine to connect to WSLg PulseServer"
            );
        }
    }
}
