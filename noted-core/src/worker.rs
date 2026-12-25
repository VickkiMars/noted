use crate::audio::{iter_pcm_frames, read_wav_pcm16, write_wav_pcm16, UtteranceSegmenter, VadConfig};
use crate::engine::{SpeechRecognizer, VadEngine};
use crate::store::NoteStore;
use crate::types::{Category, CoreError, CoreResult, Note};
use chrono::Utc;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::thread::{self, JoinHandle};
use uuid::Uuid;

pub type NoteUpdateCallback = Arc<dyn Fn(&Note) + Send + Sync>;

/// Crash-safe FIFO background worker that transcribes persisted `recorded` notes.
pub struct TranscriptionWorker {
    store: NoteStore,
    recognizer: Arc<dyn SpeechRecognizer>,
    on_update: Option<NoteUpdateCallback>,
}

impl TranscriptionWorker {
    pub fn new(
        store: NoteStore,
        recognizer: Arc<dyn SpeechRecognizer>,
        on_update: Option<NoteUpdateCallback>,
    ) -> Self {
        Self {
            store,
            recognizer,
            on_update,
        }
    }

    pub fn recover_on_startup(&self) -> CoreResult<usize> {
        self.store.recover_interrupted_jobs()
    }

    /// Processes a single queued note. Never deletes raw WAV on failure, and only
    /// deletes after DB commit succeeds when `keep_audio_after_transcription == false`.
    pub fn process_next(&self) -> CoreResult<Option<Note>> {
        let Some(claimed) = self.store.claim_next_pending_note()? else {
            return Ok(None);
        };
        if let Some(cb) = &self.on_update {
            cb(&claimed);
        }

        let audio_path = match &claimed.audio_path {
            Some(p) if !p.is_empty() => p.clone(),
            _ => {
                let failed = self.store.mark_failed(&claimed.id, "missing audio_path")?;
                if let Some(cb) = &self.on_update {
                    cb(&failed);
                }
                return Ok(Some(failed));
            }
        };

        match self.recognizer.transcribe_wav(Path::new(&audio_path)) {
            Ok(raw_text) => {
                let settings = self.store.get_settings()?;
                let delete_audio = !settings.keep_audio_after_transcription;
                // Commit DB state first so a crash never leaves orphaned textless metadata.
                let updated = self
                    .store
                    .mark_transcribed(&claimed.id, &raw_text, delete_audio)?;
                if delete_audio {
                    let _ = std::fs::remove_file(&audio_path);
                }
                if let Some(cb) = &self.on_update {
                    cb(&updated);
                }
                Ok(Some(updated))
            }
            Err(err) => {
                let failed = self.store.mark_failed(&claimed.id, &err.to_string())?;
                if let Some(cb) = &self.on_update {
                    cb(&failed);
                }
                Ok(Some(failed))
            }
        }
    }

    pub fn drain_all(&self) -> CoreResult<Vec<Note>> {
        let mut processed = Vec::new();
        while let Some(note) = self.process_next()? {
            processed.push(note);
        }
        Ok(processed)
    }

    pub fn spawn_background(self) -> WorkerHandle {
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let sig_bg = Arc::clone(&signal);
        let stop_bg = Arc::clone(&shutdown);

        let join = thread::spawn(move || {
            let _ = self.recover_on_startup();
            loop {
                while let Ok(Some(_)) = self.process_next() {}
                if stop_bg.load(Ordering::SeqCst) {
                    break;
                }
                let (lock, cv) = &*sig_bg;
                let mut wake = lock.lock().expect("worker signal lock poisoned");
                while !*wake && !stop_bg.load(Ordering::SeqCst) {
                    wake = cv.wait(wake).expect("worker condvar poisoned");
                }
                *wake = false;
            }
        });

        WorkerHandle {
            signal,
            shutdown,
            join: Some(join),
        }
    }
}

pub struct WorkerHandle {
    signal: Arc<(Mutex<bool>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn notify(&self) {
        let (lock, cv) = &*self.signal;
        if let Ok(mut wake) = lock.lock() {
            *wake = true;
            cv.notify_one();
        }
    }

    pub fn shutdown(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.notify();
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.notify();
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

/// Bridges VAD segmentation, WAV persistence, and SQLite queueing.
pub struct CaptureCoordinator {
    store: NoteStore,
    audio_dir: PathBuf,
    vad_config: VadConfig,
}

impl CaptureCoordinator {
    pub fn new(store: NoteStore, audio_dir: PathBuf, vad_config: VadConfig) -> Self {
        Self {
            store,
            audio_dir,
            vad_config,
        }
    }

    /// Feeds a 16 kHz mono WAV file through the exact same frame-by-frame VAD + pre-roll
    /// pipeline used for live microphone capture, persisting each detected utterance.
    pub fn ingest_wav_file(
        &self,
        wav_path: &Path,
        category: Category,
        vad: &mut dyn VadEngine,
        started_at_ms: Option<i64>,
    ) -> CoreResult<Vec<Note>> {
        let samples = read_wav_pcm16(wav_path)?;
        let frames = iter_pcm_frames(&samples);
        let mut segmenter = UtteranceSegmenter::new(self.vad_config);
        let mut created = Vec::new();
        let base_ts = started_at_ms.unwrap_or_else(|| Utc::now().timestamp_millis());

        for (idx, frame) in frames.iter().enumerate() {
            let prob = vad.speech_probability(frame)?;
            if let Some(utt) = segmenter.push_frame(frame, prob) {
                let offset_ms = ((idx as i64) * 32) - utt.duration_ms;
                let ts = (base_ts + offset_ms.max(0)).max(base_ts);
                created.push(self.persist_utterance(utt, ts, category)?);
            }
        }
        if let Some(utt) = segmenter.flush() {
            created.push(self.persist_utterance(utt, base_ts, category)?);
        }
        Ok(created)
    }

    pub fn persist_utterance(
        &self,
        utt: crate::audio::RecordedUtterance,
        started_at: i64,
        category: Category,
    ) -> CoreResult<Note> {
        std::fs::create_dir_all(&self.audio_dir)?;
        let filename = format!("{}.wav", Uuid::new_v4());
        let path = self.audio_dir.join(filename);
        write_wav_pcm16(&path, &utt.samples)?;
        let path_str = path
            .to_str()
            .ok_or_else(|| CoreError::InvalidInput("non-utf8 audio path".into()))?;
        self.store
            .insert_recorded_note(started_at, utt.duration_ms, path_str, category, &utt.waveform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::write_wav_pcm16;
    use crate::types::{AppSettings, NoteStatus};
    use std::sync::atomic::AtomicUsize;
    use tempfile::tempdir;

    struct FlakyRecognizer {
        fail_first_n: AtomicUsize,
        transcript: String,
    }

    impl SpeechRecognizer for FlakyRecognizer {
        fn transcribe_wav(&self, wav_path: &Path) -> CoreResult<String> {
            assert!(wav_path.exists(), "wav file must exist when recognizer runs");
            let remaining = self.fail_first_n.load(Ordering::SeqCst);
            if remaining > 0 {
                self.fail_first_n.fetch_sub(1, Ordering::SeqCst);
                return Err(CoreError::Engine("simulated inference failure".into()));
            }
            Ok(self.transcript.clone())
        }
    }

    #[test]
    fn ac2_1_and_ac2_2_keep_vs_delete_audio_setting() {
        let dir = tempdir().unwrap();
        let store = NoteStore::open(&dir.path().join("noted.db")).unwrap();

        let wav1 = dir.path().join("u1.wav");
        write_wav_pcm16(&wav1, &[100i16; 1600]).unwrap();
        let n1 = store
            .insert_recorded_note(1_700_000_000_000, 100, wav1.to_str().unwrap(), Category::Idea, &[30])
            .unwrap();

        let rec = Arc::new(FlakyRecognizer {
            fail_first_n: AtomicUsize::new(0),
            transcript: "Ceramic mug glaze idea".into(),
        });
        let worker = TranscriptionWorker::new(store.clone(), rec.clone(), None);

        // Default keep_audio = true preserves WAV
        let done1 = worker.process_next().unwrap().unwrap();
        assert_eq!(done1.id, n1.id);
        assert_eq!(done1.status, NoteStatus::Transcribed);
        assert_eq!(done1.raw_text, "Ceramic mug glaze idea");
        assert!(done1.audio_path.is_some());
        assert!(wav1.exists());

        // Toggle keep_audio = false deletes WAV strictly after DB commit
        store
            .update_settings(&AppSettings {
                keep_audio_after_transcription: false,
                ..AppSettings::default()
            })
            .unwrap();

        let wav2 = dir.path().join("u2.wav");
        write_wav_pcm16(&wav2, &[200i16; 1600]).unwrap();
        let n2 = store
            .insert_recorded_note(1_700_000_010_000, 100, wav2.to_str().unwrap(), Category::Call, &[40])
            .unwrap();

        let done2 = worker.process_next().unwrap().unwrap();
        assert_eq!(done2.id, n2.id);
        assert_eq!(done2.status, NoteStatus::Transcribed);
        assert!(done2.audio_path.is_none());
        assert!(!wav2.exists(), "WAV must be deleted when keep_audio is false");
    }

    #[test]
    fn ac2_3_failure_preserves_wav_even_when_delete_enabled_and_retry_succeeds() {
        let dir = tempdir().unwrap();
        let store = NoteStore::open(&dir.path().join("noted.db")).unwrap();
        store
            .update_settings(&AppSettings {
                keep_audio_after_transcription: false,
                ..AppSettings::default()
            })
            .unwrap();

        let wav = dir.path().join("retry.wav");
        write_wav_pcm16(&wav, &[300i16; 1600]).unwrap();
        let note = store
            .insert_recorded_note(1_700_000_000_000, 100, wav.to_str().unwrap(), Category::Studio, &[50])
            .unwrap();

        let rec = Arc::new(FlakyRecognizer {
            fail_first_n: AtomicUsize::new(1),
            transcript: "Recovered transcript".into(),
        });
        let worker = TranscriptionWorker::new(store.clone(), rec, None);

        let failed = worker.process_next().unwrap().unwrap();
        assert_eq!(failed.id, note.id);
        assert_eq!(failed.status, NoteStatus::Failed);
        assert!(wav.exists(), "raw WAV must NEVER be deleted on transcription failure");

        let requeued = store.retry_failed_notes().unwrap();
        assert_eq!(requeued, 1);

        let succeeded = worker.process_next().unwrap().unwrap();
        assert_eq!(succeeded.status, NoteStatus::Transcribed);
        assert_eq!(succeeded.raw_text, "Recovered transcript");
        assert!(!wav.exists(), "WAV deleted only after retry succeeds");
    }

    #[test]
    fn ac2_4_startup_recovery_resumes_interrupted_transcribing_rows_without_duplicates() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("noted.db");
        let wav = dir.path().join("crash.wav");
        write_wav_pcm16(&wav, &[400i16; 1600]).unwrap();

        // Simulate a prior process claiming a note and crashing mid-transcription
        {
            let store = NoteStore::open(&db_path).unwrap();
            store
                .insert_recorded_note(1_700_000_000_000, 100, wav.to_str().unwrap(), Category::Craft, &[60])
                .unwrap();
            let claimed = store.claim_next_pending_note().unwrap().unwrap();
            assert_eq!(claimed.status, NoteStatus::Transcribing);
        }

        // Fresh process startup
        let store = NoteStore::open(&db_path).unwrap();
        let rec = Arc::new(FlakyRecognizer {
            fail_first_n: AtomicUsize::new(0),
            transcript: "Survived abrupt restart".into(),
        });
        let worker = TranscriptionWorker::new(store.clone(), rec, None);

        let recovered = worker.recover_on_startup().unwrap();
        assert_eq!(recovered, 1);

        let processed = worker.drain_all().unwrap();
        assert_eq!(processed.len(), 1);
        assert_eq!(processed[0].status, NoteStatus::Transcribed);
        assert_eq!(processed[0].raw_text, "Survived abrupt restart");

        let all = store.list_notes(None, None, None).unwrap();
        assert_eq!(all.len(), 1, "must not duplicate note rows on recovery");
    }
}
