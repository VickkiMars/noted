pub mod audio;
pub mod engine;
pub mod models;
pub mod store;
pub mod types;
pub mod worker;

pub use audio::{
    compute_waveform_bars, iter_pcm_frames, read_wav_pcm16, write_wav_pcm16, PcmRingBuffer,
    RecordedUtterance, UtteranceSegmenter, VadConfig,
};
pub use engine::{EnergyVad, SpeechRecognizer, VadEngine};
pub use models::{ModelManager, ModelSpec};
pub use store::NoteStore;
pub use types::{
    AppConfig, AppSettings, Category, CoreError, CoreResult, ModelStatus, Note, NoteStatus,
    CHANNELS, FRAME_SAMPLES, SAMPLE_RATE_HZ,
};
pub use worker::{CaptureCoordinator, TranscriptionWorker, WorkerHandle};
