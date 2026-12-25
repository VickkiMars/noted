use crate::types::CoreResult;
use std::path::Path;

/// Frame-level voice activity detector returning speech probability in `[0.0, 1.0]`.
pub trait VadEngine: Send {
    fn speech_probability(&mut self, frame: &[i16]) -> CoreResult<f32>;
}

/// Post-utterance offline speech recognizer turning a 16 kHz mono WAV into text.
pub trait SpeechRecognizer: Send + Sync {
    fn transcribe_wav(&self, wav_path: &Path) -> CoreResult<String>;
}

/// Deterministic RMS energy VAD for tests and offline fallback before Silero weights are loaded.
#[derive(Debug, Clone)]
pub struct EnergyVad {
    /// PCM16 amplitude at which speech probability reaches ~1.0.
    pub scale_rms: f32,
}

impl Default for EnergyVad {
    fn default() -> Self {
        Self { scale_rms: 1800.0 }
    }
}

impl VadEngine for EnergyVad {
    fn speech_probability(&mut self, frame: &[i16]) -> CoreResult<f32> {
        if frame.is_empty() {
            return Ok(0.0);
        }
        let sum_sq: f64 = frame.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / frame.len() as f64).sqrt() as f32;
        Ok((rms / self.scale_rms).clamp(0.0, 1.0))
    }
}

/// Unconfigured recognizer returned when Whisper weights are not yet installed on disk.
#[derive(Debug, Default)]
pub struct MissingModelRecognizer;

impl SpeechRecognizer for MissingModelRecognizer {
    fn transcribe_wav(&self, _wav_path: &Path) -> CoreResult<String> {
        Err(crate::types::CoreError::Engine(
            "Whisper tiny.en model is not installed yet — download it in Models".into(),
        ))
    }
}

#[cfg(feature = "sherpa")]
pub mod sherpa {
    use super::*;
    use crate::audio::read_wav_pcm16;
    use crate::types::{CoreError, SAMPLE_RATE_HZ};
    use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineWhisperModelConfig};
    use std::sync::Mutex;

    pub struct SherpaWhisperRecognizer {
        recognizer: Mutex<OfflineRecognizer>,
    }

    impl SherpaWhisperRecognizer {
        pub fn new(encoder: &Path, decoder: &Path, tokens: &Path) -> CoreResult<Self> {
            let mut cfg = OfflineRecognizerConfig::default();
            cfg.model_config.whisper = OfflineWhisperModelConfig {
                encoder: Some(encoder.to_string_lossy().into_owned()),
                decoder: Some(decoder.to_string_lossy().into_owned()),
                language: Some("en".into()),
                task: Some("transcribe".into()),
                ..Default::default()
            };
            cfg.model_config.tokens = Some(tokens.to_string_lossy().into_owned());
            cfg.model_config.provider = Some("cpu".into());

            let recognizer = OfflineRecognizer::create(&cfg)
                .ok_or_else(|| CoreError::Engine("failed to initialize sherpa-onnx Whisper".into()))?;
            Ok(Self {
                recognizer: Mutex::new(recognizer),
            })
        }
    }

    impl SpeechRecognizer for SherpaWhisperRecognizer {
        fn transcribe_wav(&self, wav_path: &Path) -> CoreResult<String> {
            let pcm16 = read_wav_pcm16(wav_path)?;
            let samples_f32: Vec<f32> = pcm16.iter().map(|&s| s as f32 / 32768.0).collect();
            let recognizer = self.recognizer.lock().expect("sherpa recognizer lock poisoned");
            let stream = recognizer.create_stream();
            stream.accept_waveform(SAMPLE_RATE_HZ as i32, &samples_f32);
            recognizer.decode(&stream);
            let text = stream
                .get_result()
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default();
            Ok(text)
        }
    }
}
