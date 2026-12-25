# Product Backlog — Noted Desktop

Assumption: Solo developer, Linux/Windows/macOS desktop via Tauri v2 (Rust + HTML/Tailwind UI), no fixed external deadline.

| ID | Story | Priority | Est. | Depends on | Notes |
|----|-------|----------|------|------------|-------|
| US-1 | Capture utterance via button with VAD & pre-roll | High | M | — | Sprint 1; riskiest: ring buffer + VAD timing |
| US-2 | Background transcription & crash-safe persistence | High | M | US-1 | Sprint 1; riskiest: crash recovery + safe audio deletion |
| US-3 | Browse timeline by day & keyword search (FTS5) | High | S | US-2 | Sprint 1; connects directly to existing UI |
| US-4 | First-run on-device model setup with size disclosure | High | S | — | Sprint 1; atomic `.part` download + size/checksum check |
| US-5 | Wake-word activation & optional GTCRN denoiser | Medium | M | US-1, US-2 | Sprint 2; VAD-gated `KeywordSpotter` + `utterance.wav -> clean.wav` toggle |
| US-6 | Hybrid semantic timeline search with relative time filters | Medium | L | US-2, US-3 | Sprint 2; MiniLM-L6-v2 int8 ONNX + BLOB cosine + RRF + 20-note/10-query eval |
| US-7 | Cross-platform desktop background tray & global hotkey | Low | S | US-1, US-5 | Sprint 3; Tauri tray + global shortcut plugins + OS installers |
