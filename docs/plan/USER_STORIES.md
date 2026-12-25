# User Stories — Noted Desktop

Goal: Local-first, cross-platform (Linux, Windows, macOS) wake-word audio note-taking app with on-device transcription, SQLite FTS5 keyword search, and hybrid semantic timeline retrieval.

Assumptions:
- A1: Single-user desktop app; all audio, transcripts, embeddings, and models stay strictly on-device with zero cloud API calls or accounts.
- A2: Default capture format is 16 kHz, mono, PCM16 in 512-sample (32 ms) frames with a 1-second (16,000-sample) pre-roll ring buffer.
- A3: Categories (`idea`, `call`, `craft`, `studio`) default to `idea` for newly transcribed notes until manually changed or auto-tagged in a later sprint.
- A4: Linux/Windows/macOS desktop builds target Tauri v2; live microphone testing on headless CI uses WAV-stream injection feeding the exact same frame pipeline.

Actors: End user (desktop note-taker), Maintainer.

---

## US-1 Capture utterance via button with VAD & pre-roll   priority: High   state: accepted
As an end user, I want to press Capture and speak naturally without my first word being cut off or mid-thought pauses ending the note early, so that complete thoughts are saved reliably as audio.
Source: "Capture... 16 kHz, 512-sample frames (32 ms). The ring buffer keeps the last ~1 s so the first words aren't clipped... Start > 0.5 for a few frames. End after 1.5-2 s below 0.35... Force-split any utterance longer than a few minutes. Keep the raw file untouched."

- AC-1.1 Given capture is active and 1.0 s of pre-speech audio sits in the ring buffer, when speech probability exceeds `0.5` for 3 consecutive 32 ms frames and then drops below `0.35` for `1.75 s` (55 frames), then one WAV file (`16 kHz`, mono, 16-bit PCM) is written containing the 1.0 s pre-roll plus the full utterance, and a note row is inserted with `status = 'recorded'` and accurate `duration_ms`.
- AC-1.2 Given speech probability pauses below `0.35` for `1.0 s` (under the 1.5–2.0 s silence threshold) and resumes above `0.5`, then the utterance is NOT split and stays a single note.
- AC-1.3 Given continuous speech exceeds the configured max utterance duration (default `180 s`), then the recorder force-splits into a saved `recorded` segment and continues capturing a fresh segment without dropping samples.
- AC-1.4 Given capture is stopped when no speech exceeded `0.5` (silence only), then no empty note row or WAV file is created.

## US-2 Background transcription & crash-safe persistence   priority: High   state: accepted   depends: US-1
As an end user, I want recorded utterances to transcribe on-device after I stop speaking and survive an app crash without losing audio, so that capture stays fast and my notes are never lost.
Source: "Transcriber: start with Whisper tiny.en. Run it only when an utterance ends, never continuously... persisted job queue so a killed app doesn't lose notes. Status moves through recorded -> denoised -> transcribed, with failed for retries. Make 'keep or delete audio after transcription' a setting."

- AC-2.1 Given a note saved with `status = 'recorded'`, when the background worker processes it with the configured recognizer, then `raw_text` is populated, `status` transitions to `'transcribed'`, and the raw WAV file remains untouched on disk when `keep_audio_after_transcription = true`.
- AC-2.2 Given `keep_audio_after_transcription = false`, when transcription succeeds, then `status` transitions to `'transcribed'`, the raw WAV file is deleted from disk, and `audio_path` is cleared (`NULL`).
- AC-2.3 Given the recognizer returns an error on a `recorded` note, then `status` transitions to `'failed'`, the raw WAV file is preserved regardless of the delete setting, and triggering retry re-queues the note and transitions it to `'transcribed'` once the engine succeeds.
- AC-2.4 Given notes remain in `recorded` or `transcribing` state from a prior abrupt shutdown, when the app restarts, then the worker automatically resumes and completes them without duplicating note rows.

## US-3 Browse timeline by day & keyword search (FTS5)   priority: High   state: accepted   depends: US-2
As an end user, I want to browse my transcribed notes by scrolling days back in time and run instant keyword search across all days, so that I can find exact names, phrases, or notes from a specific day.
Source: "scrollable horizontal at the top... days: Mon Tue... taking you back in time, tapping each should naturally show the recordings for that day... SQLite + FTS5... Keyword search wins on names and exact terms."

- AC-3.1 Given notes stored across multiple calendar days, when I select a day in the timeline strip, then only notes whose `started_at` falls on that local calendar day are returned, ordered newest first.
- AC-3.2 Given transcribed notes exist across multiple days, when I query a keyword present in `raw_text` or `edited_text` (e.g. `"stoneware"` or `"Sam"`), then FTS5 returns matching notes ranked by relevance with their original `started_at` day and timestamp.
- AC-3.3 Given a note's `edited_text` is updated by the user, then subsequent FTS5 searches match the updated `edited_text` and no longer match removed words from the old text.
- AC-3.4 Given a search query containing FTS5 syntax characters (e.g. `"C++ \"unclosed" OR *`), then the query is sanitized and returns valid results (or empty list) without returning a SQL error.

## US-4 First-run on-device model setup with size disclosure   priority: High   state: accepted
As an end user, I want to see exact model file sizes before downloading on-device speech models on first run, so that I stay in control of disk usage and bandwidth while keeping the app installer small.
Source: "Check each model's file size on its release page before downloading, since the Whisper and Moonshine models are the big downloads." + confirmed default: "Download on first run (displaying exact file sizes before downloading) into local app data."

- AC-4.1 Given models are not yet downloaded, when I request model status, then each required model (`silero-vad`, `whisper-tiny-en`) reports `installed = false`, its expected byte size (or remote `Content-Length`), and target local app-data path without starting a download automatically.
- AC-4.2 Given I trigger a model download, when the transfer completes and checksum/size verification passes, then the file is atomically moved from `.part` to its final path and reports `installed = true`.
- AC-4.3 Given a download fails mid-stream or fails checksum verification, then no corrupt final model file is left behind (`.part` is cleaned up or resumable) and an actionable error is returned.

## US-5 Wake-word activation & optional GTCRN denoiser   priority: Medium   state: pending   depends: US-1, US-2
As an end user, I want VAD-gated wake-word spotting ("noted") and a toggleable post-utterance GTCRN denoiser, so that I can capture hands-free and compare denoised vs raw transcription quality on real recordings.
Source: "Put [wakeword] between VAD and Recorder. VAD gates the wakeword engine so it only runs while someone speaks... Denoiser (GTCRN) utterance.wav -> clean.wav (toggle)."

- AC-5.1 Given wake-word mode is enabled, when VAD detects speech that does NOT contain the wake phrase, then no recording is saved.
- AC-5.2 Given wake-word mode is enabled, when VAD detects speech beginning with the wake phrase `"noted"`, then the recorder captures until VAD speech-end and queues the utterance.
- AC-5.3 Given `enable_denoiser = true`, when a `recorded` note is processed, then `utterance.wav` is preserved, a denoised `clean.wav` is produced (`status = 'denoised'`), and transcription runs on `clean.wav`.
- AC-5.4 Given `enable_denoiser = false`, then the denoiser stage is skipped and transcription runs directly on `utterance.wav`.

## US-6 Hybrid semantic timeline search with relative time filters   priority: Medium   state: pending   depends: US-2, US-3
As an end user, I want to ask meaning-based questions with relative time hints ("when did I first say I was tired last week?"), so that I can locate past notes even when I forget the exact words.
Source: "embed (MiniLM-class model, int8, on-device) -> store vector next to the note row... time filter if present ('last week', '3 days ago') -> keyword hits (FTS5) + vector hits (cosine similarity) -> merge with reciprocal rank fusion -> return top results with timestamps."

- AC-6.1 Given a note finishes transcription and the MiniLM int8 model is installed, then its embedding vector is computed in the same background job and stored as a `BLOB` on the note row.
- AC-6.2 Given 20 benchmark notes and 10 paraphrased queries (e.g. `"felt worn out"` for a note containing `"tired"`), when hybrid RRF search runs, then the target note ranks in the top 3 for at least 8 of 10 queries.
- AC-6.3 Given a query with a relative time expression (`"last week"`, `"3 days ago"`, `"yesterday"`), then candidate notes are filtered to that timestamp range before ranking, excluding matching notes outside that window.
- AC-6.4 Given the embedding model is not installed yet, when I search, then hybrid search degrades gracefully to FTS5 keyword search with time filtering rather than failing.

## US-7 Cross-platform desktop background tray & global hotkey   priority: Low   state: pending   depends: US-1, US-5
As an end user on Linux, Windows, or macOS, I want Noted to sit quietly in the system tray and respond to a global shortcut, so that I can capture thoughts from any application without switching windows.
Source: "WE're building Noted Desktop for Linux-Windows-Mac" + "A button or widget trigger skips the wakeword step." (assumed A1)

- AC-7.1 Given the window is closed, when `run_in_tray = true`, then the app remains resident in the system tray and continues listening if wake-word is armed.
- AC-7.2 Given the user presses the configured global capture shortcut while another app has focus, then capture starts immediately and skips wake-word detection.
- AC-7.3 Given the global shortcut conflicts with an OS shortcut, then startup succeeds and reports a non-fatal warning with fallback to the in-app Capture button.

---

## Non-goals
- No LLM / generative "G" in RAG in v1 (retrieval-only ranked timeline results).
- No external vector database (no Qdrant, Pinecone, or sqlite-vec in v1 — raw BLOB + in-code cosine similarity).
- No cloud sync, user accounts, telemetry, or paid APIs.
- No continuous streaming ASR while idle (transcriber runs strictly post-utterance).
- No Python runtime or sidecar dependency in Noted Desktop.

## System scenario (walking skeleton — Sprint 1)
A first-time desktop user checks model status with exact byte sizes (US-4), confirms download of Silero VAD + Whisper `tiny.en`, presses Capture in the Noted UI, speaks an utterance with a brief mid-thought pause (US-1), stops; the 1 s pre-roll + utterance is saved as `utterance.wav` with `status = 'recorded'`, the background worker transcribes it to `status = 'transcribed'` while respecting the audio-retention setting (US-2), and the user sees the new note under Today, switches days in the horizontal strip, and retrieves it via FTS5 keyword search (US-3).

## Definition of Done (project level)
1. Every Sprint AC has recorded automated or command-verified proof.
2. The Sprint 1 walking-skeleton system scenario passes end to end.
3. `cargo test` and `cargo clippy -- -D warnings` pass cleanly for all compiled crates (any system-dependency limitation for Linux WebKitGTK bundling is explicitly reported with exact missing packages and proof of what was tested).
4. No hidden blocked items; all assumptions and follow-up prerequisites are explicitly listed.
