use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

pub const SAMPLE_RATE_HZ: u32 = 16_000;
pub const CHANNELS: u16 = 1;
pub const FRAME_SAMPLES: usize = 512; // 32 ms @ 16 kHz

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("wav error: {0}")]
    Wav(#[from] hound::Error),
    #[error("engine error: {0}")]
    Engine(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
}

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Idea,
    Call,
    Craft,
    Studio,
}

impl Category {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idea => "idea",
            Self::Call => "call",
            Self::Craft => "craft",
            Self::Studio => "studio",
        }
    }

    pub fn parse(value: &str) -> CoreResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "idea" => Ok(Self::Idea),
            "call" => Ok(Self::Call),
            "craft" => Ok(Self::Craft),
            "studio" => Ok(Self::Studio),
            other => Err(CoreError::InvalidInput(format!("unknown category: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteStatus {
    Recorded,
    Denoised,
    Transcribing,
    Transcribed,
    Failed,
}

impl NoteStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
            Self::Denoised => "denoised",
            Self::Transcribing => "transcribing",
            Self::Transcribed => "transcribed",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> CoreResult<Self> {
        match value {
            "recorded" => Ok(Self::Recorded),
            "denoised" => Ok(Self::Denoised),
            "transcribing" => Ok(Self::Transcribing),
            "transcribed" => Ok(Self::Transcribed),
            "failed" => Ok(Self::Failed),
            other => Err(CoreError::InvalidInput(format!("unknown status: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub started_at: i64,
    pub duration_ms: i64,
    pub audio_path: Option<String>,
    pub raw_text: String,
    pub edited_text: Option<String>,
    pub category: Category,
    pub status: NoteStatus,
    pub error_message: Option<String>,
    pub waveform: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub keep_audio_after_transcription: bool,
    pub enable_denoiser: bool,
    pub wake_word_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            keep_audio_after_transcription: true,
            enable_denoiser: false,
            wake_word_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub expected_bytes: u64,
    pub remote_bytes: Option<u64>,
    pub installed: bool,
    pub local_path: String,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub audio_dir: PathBuf,
    pub models_dir: PathBuf,
}

impl AppConfig {
    pub fn from_data_dir(data_dir: PathBuf) -> Self {
        Self {
            db_path: data_dir.join("noted.db"),
            audio_dir: data_dir.join("audio"),
            models_dir: data_dir.join("models"),
            data_dir,
        }
    }

    pub fn ensure_dirs(&self) -> CoreResult<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.audio_dir)?;
        std::fs::create_dir_all(&self.models_dir)?;
        Ok(())
    }
}
