use chrono::Utc;
use noted_core::engine::MissingModelRecognizer;
use noted_core::{
    AppConfig, AppSettings, CaptureCoordinator, Category, CoreError, EnergyVad, ModelManager,
    ModelStatus, Note, NoteStore, SpeechRecognizer, TranscriptionWorker, VadConfig, WorkerHandle,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
}

impl From<CoreError> for ApiError {
    fn from(err: CoreError) -> Self {
        let code = match &err {
            CoreError::InvalidInput(_) => "invalid_input",
            CoreError::NotFound(_) => "not_found",
            CoreError::Db(_) => "db_error",
            CoreError::Io(_) => "io_error",
            CoreError::Wav(_) => "invalid_wav",
            CoreError::Engine(_) => "engine_error",
            CoreError::Network(_) => "network_error",
            CoreError::ChecksumMismatch { .. } => "checksum_mismatch",
        };
        Self {
            code,
            message: err.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct CaptureStateEvent {
    capturing: bool,
    speech_active: bool,
    elapsed_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
struct StopCaptureResponse {
    capturing: bool,
    created_note_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ModelProgressEvent {
    model_id: String,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct RetryResponse {
    requeued: usize,
}

struct CaptureSession {
    active: bool,
    started_at_ms: i64,
    category: Category,
}

struct AppState {
    store: NoteStore,
    models: ModelManager,
    coordinator: CaptureCoordinator,
    worker_handle: WorkerHandle,
    capture: Mutex<CaptureSession>,
}

fn parse_optional_category(raw: Option<String>) -> Result<Option<Category>, ApiError> {
    match raw.as_deref().map(str::trim) {
        None | Some("") | Some("all") => Ok(None),
        Some(other) => Category::parse(other).map(Some).map_err(ApiError::from),
    }
}

#[tauri::command]
fn list_notes(
    state: State<'_, AppState>,
    day_start_ms: Option<i64>,
    day_end_ms: Option<i64>,
    category: Option<String>,
) -> Result<Vec<Note>, ApiError> {
    let cat = parse_optional_category(category)?;
    state
        .store
        .list_notes(day_start_ms, day_end_ms, cat)
        .map_err(ApiError::from)
}

#[tauri::command]
fn search_notes(
    state: State<'_, AppState>,
    query: String,
    category: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<Note>, ApiError> {
    let cat = parse_optional_category(category)?;
    state
        .store
        .search_notes(&query, cat, limit.unwrap_or(50))
        .map_err(ApiError::from)
}

#[tauri::command]
fn update_note(
    state: State<'_, AppState>,
    id: String,
    edited_text: Option<String>,
    category: Option<String>,
) -> Result<Note, ApiError> {
    let cat = parse_optional_category(category)?;
    state
        .store
        .update_note(&id, edited_text, cat)
        .map_err(ApiError::from)
}

#[tauri::command]
fn create_quick_note(
    state: State<'_, AppState>,
    text: String,
    category: Option<String>,
    duration_ms: Option<i64>,
) -> Result<Note, ApiError> {
    let cat = parse_optional_category(category)?.unwrap_or(Category::Idea);
    let bars = vec![34, 62, 48, 86, 52, 74, 88, 42, 68, 76, 44, 58, 36, 28];
    state
        .store
        .insert_transcribed_note(
            Utc::now().timestamp_millis(),
            duration_ms.unwrap_or(8_000),
            &text,
            cat,
            &bars,
        )
        .map_err(ApiError::from)
}

#[tauri::command]
fn start_capture(
    app: AppHandle,
    state: State<'_, AppState>,
    category: Option<String>,
) -> Result<CaptureStateEvent, ApiError> {
    let cat = parse_optional_category(category)?.unwrap_or(Category::Idea);
    let mut session = state.capture.lock().expect("capture lock poisoned");
    if session.active {
        return Err(ApiError {
            code: "already_capturing",
            message: "capture session is already running".into(),
        });
    }
    session.active = true;
    session.started_at_ms = Utc::now().timestamp_millis();
    session.category = cat;

    let evt = CaptureStateEvent {
        capturing: true,
        speech_active: false,
        elapsed_ms: 0,
    };
    let _ = app.emit("capture:state", &evt);
    Ok(evt)
}

#[tauri::command]
fn stop_capture(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<StopCaptureResponse, ApiError> {
    let mut session = state.capture.lock().expect("capture lock poisoned");
    if !session.active {
        return Err(ApiError {
            code: "not_capturing",
            message: "no active capture session".into(),
        });
    }
    session.active = false;
    let elapsed = Utc::now().timestamp_millis() - session.started_at_ms;
    let _ = app.emit(
        "capture:state",
        CaptureStateEvent {
            capturing: false,
            speech_active: false,
            elapsed_ms: elapsed.max(0),
        },
    );
    Ok(StopCaptureResponse {
        capturing: false,
        created_note_ids: Vec::new(),
    })
}

#[tauri::command]
fn ingest_wav(
    state: State<'_, AppState>,
    wav_path: String,
    category: Option<String>,
) -> Result<Vec<Note>, ApiError> {
    let cat = parse_optional_category(category)?.unwrap_or(Category::Idea);
    let mut vad = EnergyVad::default();
    let notes = state
        .coordinator
        .ingest_wav_file(&PathBuf::from(wav_path), cat, &mut vad, None)
        .map_err(ApiError::from)?;
    if !notes.is_empty() {
        state.worker_handle.notify();
    }
    Ok(notes)
}

#[tauri::command]
fn retry_failed_notes(state: State<'_, AppState>) -> Result<RetryResponse, ApiError> {
    let requeued = state.store.retry_failed_notes().map_err(ApiError::from)?;
    if requeued > 0 {
        state.worker_handle.notify();
    }
    Ok(RetryResponse { requeued })
}

#[tauri::command]
fn get_models_status(
    state: State<'_, AppState>,
    fetch_remote_sizes: Option<bool>,
) -> Result<Vec<ModelStatus>, ApiError> {
    state
        .models
        .list_status(fetch_remote_sizes.unwrap_or(false))
        .map_err(ApiError::from)
}

#[tauri::command]
fn download_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<ModelStatus, ApiError> {
    let id_clone = model_id.clone();
    state
        .models
        .download_model(&model_id, move |downloaded, total| {
            let _ = app.emit(
                "model:progress",
                ModelProgressEvent {
                    model_id: id_clone.clone(),
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                },
            );
        })
        .map_err(ApiError::from)
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, ApiError> {
    state.store.get_settings().map_err(ApiError::from)
}

#[tauri::command]
fn update_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, ApiError> {
    state.store.update_settings(&settings).map_err(ApiError::from)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from(".noted-data"));
            let config = AppConfig::from_data_dir(data_dir);
            config.ensure_dirs().map_err(|e| e.to_string())?;

            let store = NoteStore::open(&config.db_path).map_err(|e| e.to_string())?;
            let models = ModelManager::with_defaults(config.models_dir.clone());
            let coordinator =
                CaptureCoordinator::new(store.clone(), config.audio_dir.clone(), VadConfig::default());

            let recognizer: Arc<dyn SpeechRecognizer> = Arc::new(MissingModelRecognizer);
            let app_handle = app.handle().clone();
            let on_update = Arc::new(move |note: &Note| {
                let _ = app_handle.emit("note:updated", note);
            });

            let worker = TranscriptionWorker::new(store.clone(), recognizer, Some(on_update));
            let worker_handle = worker.spawn_background();

            app.manage(AppState {
                store,
                models,
                coordinator,
                worker_handle,
                capture: Mutex::new(CaptureSession {
                    active: false,
                    started_at_ms: 0,
                    category: Category::Idea,
                }),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_notes,
            search_notes,
            update_note,
            create_quick_note,
            start_capture,
            stop_capture,
            ingest_wav,
            retry_failed_notes,
            get_models_status,
            download_model,
            get_settings,
            update_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running noted desktop");
}
