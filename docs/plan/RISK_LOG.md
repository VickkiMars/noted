# Risk Log — Noted Desktop

Owner: Security & Reliability Reviewer

| ID | Where | Failure or abuse | Disposition |
|----|-------|------------------|-------------|
| R1 | Audio ring buffer & VAD thread (`noted-core/src/audio.rs`) | Shared mutex contention or heap allocation in audio callback drops frames or clips first words | mitigated: item 1.3 (fixed-capacity pre-allocated ring buffer + bounded frame channel); covered: AC-1.1, AC-1.3 |
| R2 | Background transcription worker (`noted-core/src/worker.rs`) | App killed mid-transcription leaves notes stuck in `transcribing` or loses audio | mitigated: item 1.5 (SQLite WAL mode + startup recovery resets `transcribing -> recorded`, atomic status transitions, audio preserved on failure); covered: AC-2.3, AC-2.4 |
| R3 | Raw audio deletion (`noted-core/src/worker.rs`) | Audio deleted before DB commit of `raw_text`, or deleted on failed transcription, causing irreversible data loss | mitigated: item 1.5 (delete `utterance.wav` strictly AFTER transactional DB commit of `status = 'transcribed'`, never on `failed`); covered: AC-2.2, AC-2.3 |
| R4 | Model downloader (`noted-core/src/models.rs`) | Partial/corrupt download, MITM tampering, or path traversal via `model_id` | mitigated: item 1.4 (allowlisted manifest IDs only, HTTPS via `rustls`, stream to `<path>.part`, verify byte count + optional SHA-256 before atomic `rename`, delete `.part` on error); covered: AC-4.2, AC-4.3 |
| R5 | FTS5 keyword search (`noted-core/src/store.rs`) | Malformed user input (`"`, `*`, `OR`, `NEAR`, `-`) causes FTS5 syntax error or SQL injection | mitigated: item 1.2 (parameterized queries + strict token quoting sanitizer for FTS5 MATCH); covered: AC-3.4 |
| R6 | Unbounded utterance recording (`noted-core/src/audio.rs`) | Stuck mic or noisy environment records indefinitely, exhausting RAM/disk | mitigated: item 1.3 (hard force-split at configurable `max_utterance_secs`, default 180 s); covered: AC-1.3 |
| R7 | Linux Tauri build host dependencies (`src-tauri`) | Host lacks `libwebkit2gtk-4.1-dev` / `libasound2-dev` system headers for full Linux GUI binary linking | mitigated: ADR-001 (isolate all core logic in `noted-core` so full test suite + clippy prove Sprint 1 end-to-end; document exact `apt install` one-liner for native GUI launch) |
