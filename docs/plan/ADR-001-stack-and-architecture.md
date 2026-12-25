# ADR-001: Cross-Platform Desktop Stack & Workspace Boundary

Status: accepted     Serves: US-1, US-2, US-3, US-4, US-5, US-6, US-7 / Linux-Windows-macOS constraint

## Context
Noted Desktop must run locally on Linux, Windows, and macOS with real-time 16 kHz audio capture (1 s ring buffer, 32 ms frames), on-device speech inference (`sherpa-onnx`: Silero VAD, KWS, GTCRN denoiser, Whisper `tiny.en` / Moonshine `tiny`), SQLite + FTS5 persistence, future quantized MiniLM embeddings, and the existing warm HTML/Tailwind UI. The user explicitly chose Tauri directly (skipping a separate Python prototype) with first-run on-device model downloads and raw WAV retention enabled by default.

## Options
- **A. Tauri v2 + Rust workspace (`noted-core` + `src-tauri`) + HTML/Tailwind UI:** Native Rust audio/ML/SQLite engine compiled into a single binary (~15 MB before models), reusing `ui/index.html` in the OS WebView. Core logic (`noted-core`) compiles and tests headlessly without GTK/WebKit headers.
- **B. Electron + Node.js (`sherpa-onnx-node`) / Python sidecar:** Reuses `ui/index.html` with identical Chromium everywhere, but ships ~150–250 MB installers, high idle RAM for an always-on tray app, and brittle cross-OS native addon or sidecar packaging.
- **C. Flutter (Dart + `sherpa_onnx` FFI):** Single codebase across desktop + Android/iOS, but discards the finished HTML/Tailwind UI and requires full Dart widget rewrite.

## Decision
Choose **Option A (Tauri v2 + Rust workspace split into `noted-core` and `src-tauri`)** because:
1. `sherpa-onnx = "2.0.4"` officially provides Rust bindings for Silero VAD, Keyword Spotting, GTCRN/DPDFNet speech enhancement, and Whisper/Moonshine ASR across Linux, Windows, and macOS.
2. Splitting pure Rust domain logic (`noted-core`: ring buffer, VAD state machine, WAV recorder, SQLite+FTS5 store, persisted job worker, model downloader, speech engine traits) from `src-tauri` (thin IPC + OS WebView shell) guarantees fast deterministic `cargo test` execution on headless Linux/CI even without `webkit2gtk-4.1-dev` installed, while keeping Tauri bindings minimal and auditable.
3. `rusqlite` (`bundled`) compiles SQLite + FTS5 identically across all three OSes with zero system SQLite drift.
4. `reqwest` with `rustls-tls` avoids OpenSSL system-library coupling across Linux distros, Windows, and macOS.

## Key Boundary Decisions
- **Speech Engine Abstraction:** `VadDetector` and `SpeechRecognizer` traits in `noted-core` isolate `sherpa-onnx` behind a `sherpa` Cargo feature flag. Production builds enable `sherpa`; unit/integration/adversarial tests run deterministically with mock/fixture engines AND real WAV fixtures without downloading 100 MB models during CI.
- **Audio Capture Abstraction:** `cpal` live microphone capture sits behind an `audio-live` feature flag in `noted-core` feeding the exact same `AudioPipeline::push_frame(&[i16; 512])` entrypoint used by WAV ingestion tests (avoiding ALSA `-dev` blockers in headless test environments while compiling cleanly on desktop targets with `libasound2-dev` / WASAPI / CoreAudio).
- **SQLite Schema (Additive, Sprint 2 Ready):** `notes` table includes `id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, embedding_blob, created_at, updated_at` + external-content FTS5 virtual table `notes_fts` synced via triggers + `settings` KV table. Sprint 2 populates `embedding_blob` with zero destructive migration.

## Consequences
- **Easier:** Reuses `ui/index.html` directly; sub-millisecond FTS5 & cosine search; tiny desktop installers; deterministic headless testing of VAD, pre-roll, crash recovery, and FTS5.
- **Harder:** Linux desktop binary compilation requires `libwebkit2gtk-4.1-dev` and `libasound2-dev` on the build host; Sprint 2 must coordinate ONNX Runtime symbol versions if both `sherpa-onnx` and `ort` are linked statically (mitigated by using `sherpa-onnx` shared feature or `ort` load-dynamic in Sprint 2).

## Reversal cost
**High** for UI shell (moving to Flutter requires UI rewrite); **Low** for ML runtime or Tauri shell because all core audio, storage, and search logic lives in `noted-core` with zero Tauri imports.
