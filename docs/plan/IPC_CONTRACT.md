# IPC Contract — Noted Desktop (`ui/index.html` <-> `src-tauri`)

Serves: US-1, US-2, US-3, US-4

All commands are invoked via `window.__TAURI__.core.invoke(command, args)`. Errors return `{ "code": "string", "message": "string" }`.

---

## `list_notes`        Serves: US-3
Request:  `{ "day_start_ms": number | null, "day_end_ms": number | null, "category": "all" | "idea" | "call" | "craft" | "studio" | null }`
Response: `NoteDto[]`
```json
[{
  "id": "string",
  "started_at": 1766655720000,
  "duration_ms": 14000,
  "audio_path": "string | null",
  "raw_text": "string",
  "edited_text": "string | null",
  "category": "idea" | "call" | "craft" | "studio",
  "status": "recorded" | "denoised" | "transcribing" | "transcribed" | "failed",
  "error_message": "string | null",
  "waveform": [34, 62, 48]
}]
```
Errors:   `db_error`

## `search_notes`      Serves: US-3
Request:  `{ "query": "string", "category": "all" | "idea" | "call" | "craft" | "studio" | null, "limit": number | null }`
Response: `NoteDto[]` (ranked by FTS5 BM25 relevance; empty query returns latest notes)
Errors:   `db_error`

## `update_note`       Serves: US-3
Request:  `{ "id": "string", "edited_text": "string | null", "category": "idea" | "call" | "craft" | "studio" | null }`
Response: `NoteDto`
Errors:   `not_found | invalid_input | db_error`

## `start_capture`     Serves: US-1
Request:  `{ "category": "idea" | "call" | "craft" | "studio" | null }`
Response: `{ "capturing": true }`
Errors:   `already_capturing | audio_device_unavailable | model_missing`

## `stop_capture`      Serves: US-1, US-2
Request:  `{}`
Response: `{ "capturing": false, "created_note_ids": ["string"] }`
Errors:   `not_capturing | io_error | db_error`

## `ingest_wav`        Serves: US-1, US-2
Request:  `{ "wav_path": "string", "category": "idea" | "call" | "craft" | "studio" | null }`
Response: `NoteDto[]` (segments emitted by VAD pipeline, queued for transcription)
Errors:   `invalid_wav | io_error | db_error`

## `create_quick_note` Serves: US-1, US-3 (fallback manual/text capture)
Request:  `{ "text": "string", "category": "idea" | "call" | "craft" | "studio", "duration_ms": number }`
Response: `NoteDto`
Errors:   `invalid_input | db_error`

## `retry_failed_notes` Serves: US-2
Request:  `{}`
Response: `{ "requeued": number }`
Errors:   `db_error`

## `get_models_status` Serves: US-4
Request:  `{ "fetch_remote_sizes": boolean | null }`
Response:
```json
[{
  "id": "silero-vad" | "whisper-tiny-en",
  "name": "string",
  "description": "string",
  "expected_bytes": 1800000,
  "remote_bytes": 1800000,
  "installed": false,
  "local_path": "string"
}]
```
Errors:   `io_error`

## `download_model`    Serves: US-4
Request:  `{ "model_id": "silero-vad" | "whisper-tiny-en" }`
Response: `ModelStatusDto` (`installed: true`)
Errors:   `unknown_model | network_error | checksum_mismatch | io_error`

## `get_settings` / `update_settings` Serves: US-2
Request (`update_settings`): `{ "keep_audio_after_transcription": boolean, "enable_denoiser": boolean, "wake_word_enabled": boolean }`
Response: `{ "keep_audio_after_transcription": boolean, "enable_denoiser": boolean, "wake_word_enabled": boolean }`
Errors:   `db_error`

---

## Backend -> Frontend Events (`window.__TAURI__.event.listen`)
- `capture:state` — `{ "capturing": boolean, "speech_active": boolean, "elapsed_ms": number }`
- `note:updated` — `NoteDto` (fired when a note transitions `recorded -> transcribing -> transcribed | failed`)
- `model:progress` — `{ "model_id": "string", "downloaded_bytes": number, "total_bytes": number | null }`
