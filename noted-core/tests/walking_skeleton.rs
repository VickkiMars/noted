use noted_core::{
    write_wav_pcm16, AppConfig, CaptureCoordinator, Category, CoreError, CoreResult, EnergyVad,
    ModelManager, ModelSpec, NoteStatus, NoteStore, SpeechRecognizer, TranscriptionWorker,
    VadConfig, FRAME_SAMPLES, SAMPLE_RATE_HZ,
};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::thread;
use tempfile::tempdir;

struct DeterministicRecognizer {
    transcript: String,
    calls: AtomicUsize,
}

impl SpeechRecognizer for DeterministicRecognizer {
    fn transcribe_wav(&self, wav_path: &Path) -> CoreResult<String> {
        assert!(wav_path.exists(), "raw wav must exist on disk");
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.transcript.clone())
    }
}

fn spawn_local_file_server(body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            if !first.starts_with("HEAD ") {
                let _ = stream.write_all(&body);
            }
            let _ = stream.flush();
        }
    });
    format!("http://{addr}/silero_vad.onnx")
}

/// End-to-end Sprint 1 system scenario chaining US-4 -> US-1 -> US-2 -> US-3.
#[test]
fn sprint1_system_scenario_end_to_end() {
    let dir = tempdir().unwrap();
    let config = AppConfig::from_data_dir(dir.path().to_path_buf());
    config.ensure_dirs().unwrap();

    // 1. US-4: Check model status with exact remote size before downloading, then download & verify.
    let model_bytes = b"silero-vad-onnx-verified-payload".to_vec();
    let sha = hex::encode(Sha256::digest(&model_bytes));
    let url = spawn_local_file_server(model_bytes.clone());
    let models = ModelManager::new(
        config.models_dir.clone(),
        vec![ModelSpec {
            id: "silero-vad".into(),
            name: "Silero VAD".into(),
            description: "VAD".into(),
            filename: "silero_vad.onnx".into(),
            url,
            expected_bytes: model_bytes.len() as u64,
            expected_sha256: Some(sha),
        }],
    );

    let before = models.list_status(true).unwrap();
    assert!(!before[0].installed);
    assert_eq!(before[0].remote_bytes, Some(model_bytes.len() as u64));

    let after = models.download_model("silero-vad", |_, _| {}).unwrap();
    assert!(after.installed);

    // 2. US-1: Feed 16 kHz mono WAV containing 1.0 s pre-roll + speech with 0.8 s pause + 1.8 s silence.
    let mut pcm = Vec::new();
    pcm.extend(vec![120i16; SAMPLE_RATE_HZ as usize]); // 1.0 s low pre-roll
    pcm.extend(vec![3_500i16; 12 * FRAME_SAMPLES]); // speech part 1
    pcm.extend(vec![50i16; 25 * FRAME_SAMPLES]); // 0.8 s pause (must NOT split)
    pcm.extend(vec![3_500i16; 12 * FRAME_SAMPLES]); // speech part 2
    pcm.extend(vec![0i16; 56 * FRAME_SAMPLES]); // 1.79 s silence (triggers end)

    let input_wav = dir.path().join("mic_capture.wav");
    write_wav_pcm16(&input_wav, &pcm).unwrap();

    let store = NoteStore::open(&config.db_path).unwrap();
    let coordinator = CaptureCoordinator::new(store.clone(), config.audio_dir.clone(), VadConfig::default());
    let day_today = 1_766_620_800_000i64; // 2025-12-25 00:00:00 UTC
    let day_prev = day_today - 86_400_000;

    let mut vad = EnergyVad::default();
    let recorded = coordinator
        .ingest_wav_file(&input_wav, Category::Idea, &mut vad, Some(day_today + 36_000_000))
        .unwrap();
    assert_eq!(recorded.len(), 1, "brief 0.8s pause must not split into 2 notes");
    assert_eq!(recorded[0].status, NoteStatus::Recorded);
    let saved_wav = Path::new(recorded[0].audio_path.as_deref().unwrap()).to_path_buf();
    assert!(saved_wav.exists());

    // 3. US-2: Background worker transcribes recorded note and keeps raw WAV by default.
    let recognizer = Arc::new(DeterministicRecognizer {
        transcript: "Try matte iron oxide slip over raw stoneware before the second firing.".into(),
        calls: AtomicUsize::new(0),
    });
    let worker = TranscriptionWorker::new(store.clone(), recognizer.clone(), None);
    let processed = worker.drain_all().unwrap();
    assert_eq!(processed.len(), 1);
    assert_eq!(processed[0].status, NoteStatus::Transcribed);
    assert_eq!(recognizer.calls.load(Ordering::SeqCst), 1);
    assert!(saved_wav.exists(), "raw WAV preserved under default keep_audio = true");

    // 4. US-3: Seed a note on previous day, verify day-filtered timeline & FTS5 search across days.
    store
        .insert_transcribed_note(
            day_prev + 36_000_000,
            12_000,
            "Natural oak plinth finish with tung oil",
            Category::Craft,
            &[30, 50],
        )
        .unwrap();

    let today_notes = store
        .list_notes(Some(day_today), Some(day_today + 86_400_000), None)
        .unwrap();
    assert_eq!(today_notes.len(), 1);
    assert!(today_notes[0].raw_text.contains("stoneware"));

    let prev_notes = store
        .list_notes(Some(day_prev), Some(day_today), None)
        .unwrap();
    assert_eq!(prev_notes.len(), 1);
    assert!(prev_notes[0].raw_text.contains("plinth"));

    let hits = store.search_notes("stoneware", None, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, processed[0].id);
}

/// ADV-1: Silence-only WAV creates zero files and zero DB rows; wrong sample rate rejected cleanly.
#[test]
fn adv1_silence_wav_and_invalid_sample_rate() {
    let dir = tempdir().unwrap();
    let store = NoteStore::open_in_memory().unwrap();
    let coordinator = CaptureCoordinator::new(store.clone(), dir.path().join("audio"), VadConfig::default());

    let silent_wav = dir.path().join("silence.wav");
    write_wav_pcm16(&silent_wav, &[0i16; 32_000]).unwrap();
    let mut vad = EnergyVad::default();
    let created = coordinator
        .ingest_wav_file(&silent_wav, Category::Call, &mut vad, None)
        .unwrap();
    assert!(created.is_empty());
    assert!(store.list_notes(None, None, None).unwrap().is_empty());

    // Write a 44.1 kHz stereo WAV and verify clean InvalidInput error
    let bad_wav = dir.path().join("bad_44k.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 44_100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&bad_wav, spec).unwrap();
    writer.write_sample(0i16).unwrap();
    writer.write_sample(0i16).unwrap();
    writer.finalize().unwrap();

    let err = coordinator
        .ingest_wav_file(&bad_wav, Category::Idea, &mut vad, None)
        .unwrap_err();
    assert!(matches!(err, CoreError::InvalidInput(_)));
}

/// ADV-2: Concurrent workers racing to claim queued notes process each note exactly once.
#[test]
fn adv2_concurrent_workers_claim_each_note_once() {
    let dir = tempdir().unwrap();
    let store = NoteStore::open(&dir.path().join("concurrent.db")).unwrap();

    for i in 0..8 {
        let wav = dir.path().join(format!("note_{i}.wav"));
        write_wav_pcm16(&wav, &[500i16; 1600]).unwrap();
        store
            .insert_recorded_note(1_700_000_000_000 + i * 1000, 100, wav.to_str().unwrap(), Category::Studio, &[40])
            .unwrap();
    }

    let recognizer = Arc::new(DeterministicRecognizer {
        transcript: "Concurrent note transcribed".into(),
        calls: AtomicUsize::new(0),
    });

    let mut handles = Vec::new();
    for _ in 0..4 {
        let w = TranscriptionWorker::new(store.clone(), recognizer.clone(), None);
        handles.push(thread::spawn(move || w.drain_all().unwrap().len()));
    }

    let total_processed: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
    assert_eq!(total_processed, 8);
    assert_eq!(recognizer.calls.load(Ordering::SeqCst), 8);
}
