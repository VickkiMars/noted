use crate::types::{CoreError, CoreResult, CHANNELS, FRAME_SAMPLES, SAMPLE_RATE_HZ};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::path::Path;

/// Fixed-capacity circular PCM16 buffer with zero heap allocation on push.
#[derive(Debug, Clone)]
pub struct PcmRingBuffer {
    buf: Vec<i16>,
    capacity: usize,
    write_pos: usize,
    len: usize,
}

impl PcmRingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            buf: vec![0; capacity],
            capacity,
            write_pos: 0,
            len: 0,
        }
    }

    pub fn push_slice(&mut self, samples: &[i16]) {
        if self.capacity == 0 {
            return;
        }
        for &s in samples {
            self.buf[self.write_pos] = s;
            self.write_pos = (self.write_pos + 1) % self.capacity;
            if self.len < self.capacity {
                self.len += 1;
            }
        }
    }

    pub fn snapshot(&self) -> Vec<i16> {
        let mut out = Vec::with_capacity(self.len);
        if self.len == 0 {
            return out;
        }
        let start = if self.len == self.capacity {
            self.write_pos
        } else {
            0
        };
        let first_len = (self.capacity - start).min(self.len);
        out.extend_from_slice(&self.buf[start..start + first_len]);
        let remaining = self.len - first_len;
        if remaining > 0 {
            out.extend_from_slice(&self.buf[0..remaining]);
        }
        out
    }

    pub fn clear(&mut self) {
        self.write_pos = 0;
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    pub start_threshold: f32,
    pub start_min_frames: usize,
    pub end_threshold: f32,
    pub end_silence_frames: usize,
    pub pre_roll_samples: usize,
    pub max_utterance_secs: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            start_threshold: 0.5,
            start_min_frames: 3,    // 3 * 32 ms = 96 ms
            end_threshold: 0.35,
            end_silence_frames: 55, // 55 * 32 ms = 1.76 s (inside 1.5-2.0 s window)
            pre_roll_samples: SAMPLE_RATE_HZ as usize, // 1.0 s pre-roll
            max_utterance_secs: 180,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedUtterance {
    pub samples: Vec<i16>,
    pub duration_ms: i64,
    pub waveform: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegmenterState {
    Idle,
    Speaking,
}

/// Hysteresis-based VAD utterance segmenter with 1 s pre-roll and max-duration force-split.
#[derive(Debug)]
pub struct UtteranceSegmenter {
    config: VadConfig,
    pre_roll: PcmRingBuffer,
    state: SegmenterState,
    consecutive_speech_frames: usize,
    consecutive_silence_frames: usize,
    active_samples: Vec<i16>,
    max_utterance_samples: usize,
}

impl UtteranceSegmenter {
    pub fn new(config: VadConfig) -> Self {
        let max_utterance_samples = (config.max_utterance_secs as usize) * (SAMPLE_RATE_HZ as usize);
        Self {
            pre_roll: PcmRingBuffer::new(config.pre_roll_samples),
            config,
            state: SegmenterState::Idle,
            consecutive_speech_frames: 0,
            consecutive_silence_frames: 0,
            active_samples: Vec::new(),
            max_utterance_samples,
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.state == SegmenterState::Speaking
    }

    /// Feed a 512-sample (32 ms) frame and its VAD speech probability [0.0, 1.0].
    /// Returns `Some(RecordedUtterance)` when speech ends or hits max duration force-split.
    pub fn push_frame(&mut self, frame: &[i16], speech_prob: f32) -> Option<RecordedUtterance> {
        match self.state {
            SegmenterState::Idle => {
                self.pre_roll.push_slice(frame);
                if speech_prob > self.config.start_threshold {
                    self.consecutive_speech_frames += 1;
                    if self.consecutive_speech_frames >= self.config.start_min_frames {
                        self.state = SegmenterState::Speaking;
                        self.consecutive_silence_frames = 0;
                        // Pre-roll already contains the triggering frames chronologically.
                        self.active_samples = self.pre_roll.snapshot();
                        self.pre_roll.clear();
                    }
                } else {
                    self.consecutive_speech_frames = 0;
                }
                None
            }
            SegmenterState::Speaking => {
                self.active_samples.extend_from_slice(frame);

                if speech_prob < self.config.end_threshold {
                    self.consecutive_silence_frames += 1;
                } else {
                    self.consecutive_silence_frames = 0;
                }

                if self.consecutive_silence_frames >= self.config.end_silence_frames {
                    let utterance = self.take_utterance();
                    self.state = SegmenterState::Idle;
                    self.consecutive_speech_frames = 0;
                    self.consecutive_silence_frames = 0;
                    return Some(utterance);
                }

                if self.active_samples.len() >= self.max_utterance_samples {
                    // Force-split while staying in Speaking state so continuous speech isn't lost.
                    let utterance = self.take_utterance();
                    self.consecutive_silence_frames = 0;
                    return Some(utterance);
                }

                None
            }
        }
    }

    /// Flush active speech when user manually stops capture. Returns `None` if silence only.
    pub fn flush(&mut self) -> Option<RecordedUtterance> {
        let out = if self.state == SegmenterState::Speaking && !self.active_samples.is_empty() {
            Some(self.take_utterance())
        } else {
            None
        };
        self.state = SegmenterState::Idle;
        self.consecutive_speech_frames = 0;
        self.consecutive_silence_frames = 0;
        self.pre_roll.clear();
        out
    }

    fn take_utterance(&mut self) -> RecordedUtterance {
        let samples = std::mem::take(&mut self.active_samples);
        let duration_ms = ((samples.len() as i64) * 1000) / (SAMPLE_RATE_HZ as i64);
        let waveform = compute_waveform_bars(&samples, 14);
        RecordedUtterance {
            samples,
            duration_ms,
            waveform,
        }
    }
}

pub fn write_wav_pcm16(path: &Path, samples: &[i16]) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let spec = WavSpec {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE_HZ,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)?;
    for &sample in samples {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(())
}

pub fn read_wav_pcm16(path: &Path) -> CoreResult<Vec<i16>> {
    let mut reader = WavReader::open(path)?;
    let spec = reader.spec();
    if spec.sample_rate != SAMPLE_RATE_HZ || spec.channels != CHANNELS {
        return Err(CoreError::InvalidInput(format!(
            "expected {} Hz mono WAV, got {} Hz {} ch",
            SAMPLE_RATE_HZ, spec.sample_rate, spec.channels
        )));
    }
    let mut samples = Vec::new();
    match spec.sample_format {
        SampleFormat::Int => {
            for s in reader.samples::<i16>() {
                samples.push(s?);
            }
        }
        SampleFormat::Float => {
            for s in reader.samples::<f32>() {
                let v = (s?.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                samples.push(v);
            }
        }
    }
    Ok(samples)
}

pub fn compute_waveform_bars(samples: &[i16], bar_count: usize) -> Vec<u8> {
    if bar_count == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![24; bar_count];
    }
    let chunk_size = (samples.len() / bar_count).max(1);
    let mut rms_vals = Vec::with_capacity(bar_count);
    let mut max_rms = 1.0f32;

    for i in 0..bar_count {
        let start = i * chunk_size;
        let end = if i + 1 == bar_count {
            samples.len()
        } else {
            ((i + 1) * chunk_size).min(samples.len())
        };
        if start >= samples.len() {
            rms_vals.push(0.0);
            continue;
        }
        let slice = &samples[start..end];
        let sum_sq: f64 = slice.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / (slice.len().max(1) as f64)).sqrt() as f32;
        if rms > max_rms {
            max_rms = rms;
        }
        rms_vals.push(rms);
    }

    rms_vals
        .into_iter()
        .map(|r| {
            let norm = (r / max_rms).clamp(0.0, 1.0);
            (22.0 + norm * 72.0).round() as u8
        })
        .collect()
}

/// Helper to iterate fixed 512-sample frames, zero-padding the final partial frame if needed.
pub fn iter_pcm_frames(samples: &[i16]) -> Vec<[i16; FRAME_SAMPLES]> {
    let mut frames = Vec::new();
    for chunk in samples.chunks(FRAME_SAMPLES) {
        let mut frame = [0i16; FRAME_SAMPLES];
        frame[..chunk.len()].copy_from_slice(chunk);
        frames.push(frame);
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn ring_buffer_preserves_last_second_chronologically() {
        let mut rb = PcmRingBuffer::new(4);
        rb.push_slice(&[1, 2, 3]);
        assert_eq!(rb.snapshot(), vec![1, 2, 3]);
        rb.push_slice(&[4, 5, 6]);
        assert_eq!(rb.snapshot(), vec![3, 4, 5, 6]);
    }

    #[test]
    fn ac1_1_pre_roll_and_hysteresis_emit_valid_pcm16_wav() {
        let mut seg = UtteranceSegmenter::new(VadConfig::default());
        let pre_frame = [100i16; FRAME_SAMPLES];
        let speech_frame = [2000i16; FRAME_SAMPLES];
        let silence_frame = [0i16; FRAME_SAMPLES];

        // 40 frames (~1.28 s) of pre-roll so ring buffer fills to exact 16,000 samples
        for _ in 0..40 {
            assert!(seg.push_frame(&pre_frame, 0.1).is_none());
        }
        // 3 frames > 0.5 starts speaking, followed by 10 frames of speech
        for _ in 0..13 {
            assert!(seg.push_frame(&speech_frame, 0.85).is_none());
        }
        assert!(seg.is_speaking());

        // 54 silence frames (< 55 threshold) should NOT end yet
        for _ in 0..54 {
            assert!(seg.push_frame(&silence_frame, 0.1).is_none());
        }
        // 55th silence frame ends utterance
        let utt = seg
            .push_frame(&silence_frame, 0.1)
            .expect("utterance should end on 55th silence frame");

        // Pre-roll (16_000) + 10 remaining speech frames + 55 silence frames
        assert_eq!(utt.samples.len(), 16_000 + 10 * FRAME_SAMPLES + 55 * FRAME_SAMPLES);
        assert_eq!(utt.samples[0], 100, "pre-roll audio must be preserved at start");
        assert_eq!(utt.waveform.len(), 14);

        // Verify WAV roundtrip is 16 kHz mono PCM16
        let dir = tempdir().unwrap();
        let wav_path = dir.path().join("utterance.wav");
        write_wav_pcm16(&wav_path, &utt.samples).unwrap();
        let loaded = read_wav_pcm16(&wav_path).unwrap();
        assert_eq!(loaded, utt.samples);
    }

    #[test]
    fn ac1_2_brief_pause_under_threshold_does_not_split() {
        let mut seg = UtteranceSegmenter::new(VadConfig::default());
        let frame = [500i16; FRAME_SAMPLES];

        for _ in 0..5 {
            assert!(seg.push_frame(&frame, 0.9).is_none());
        }
        // 1.0 s pause (31 frames < 55)
        for _ in 0..31 {
            assert!(seg.push_frame(&frame, 0.2).is_none());
        }
        // Resume speech
        for _ in 0..10 {
            assert!(seg.push_frame(&frame, 0.85).is_none());
        }
        assert!(seg.is_speaking());

        let flushed = seg.flush().expect("single unbroken utterance");
        assert_eq!(flushed.samples.len(), (5 + 31 + 10) * FRAME_SAMPLES);
    }

    #[test]
    fn ac1_3_continuous_speech_force_splits_at_max_duration() {
        let cfg = VadConfig {
            max_utterance_secs: 2, // 32,000 samples for fast test
            pre_roll_samples: 1024,
            ..VadConfig::default()
        };
        let mut seg = UtteranceSegmenter::new(cfg);
        let frame = [1000i16; FRAME_SAMPLES];

        let mut emitted = Vec::new();
        // Feed 130 frames (~4.16 s) of continuous speech
        for _ in 0..130 {
            if let Some(u) = seg.push_frame(&frame, 0.9) {
                emitted.push(u);
            }
        }
        if let Some(tail) = seg.flush() {
            emitted.push(tail);
        }

        assert!(emitted.len() >= 2, "expected force-split into >=2 segments, got {}", emitted.len());
        assert!(emitted[0].samples.len() >= 32_000);
    }

    #[test]
    fn ac1_4_silence_only_emits_no_utterance() {
        let mut seg = UtteranceSegmenter::new(VadConfig::default());
        let silence = [0i16; FRAME_SAMPLES];
        for _ in 0..100 {
            assert!(seg.push_frame(&silence, 0.2).is_none());
        }
        assert!(seg.flush().is_none());
    }
}
