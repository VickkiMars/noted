# Sprint 1 Acceptance Table — Noted Desktop

Owner: QA / Adversarial Verifier

| AC | Command or observation | Result | Pass |
|----|------------------------|--------|------|
| AC-1.1 | `cargo test -p noted-core audio::tests::ac1_1` + `walking_skeleton` | 1 s pre-roll + hysteresis start/end emits 16 kHz mono PCM16 WAV & `recorded` row | yes |
| AC-1.2 | `cargo test -p noted-core audio::tests::ac1_2` + `walking_skeleton` | 0.8–1.0 s pause kept as single unbroken utterance | yes |
| AC-1.3 | `cargo test -p noted-core audio::tests::ac1_3` | Continuous speech force-splits at max duration into >=2 segments | yes |
| AC-1.4 | `cargo test -p noted-core audio::tests::ac1_4` | Silence-only stream emits `None` (0 files, 0 rows) | yes |
| AC-2.1 | `cargo test -p noted-core worker::tests::ac2_1_and_ac2_2` | `recorded -> transcribed`, WAV preserved when `keep_audio = true` | yes |
| AC-2.2 | `cargo test -p noted-core worker::tests::ac2_1_and_ac2_2` | `keep_audio = false` commits DB then removes WAV and clears `audio_path` | yes |
| AC-2.3 | `cargo test -p noted-core worker::tests::ac2_3` | Failure marks `failed`, keeps WAV even when delete enabled, retry succeeds | yes |
| AC-2.4 | `cargo test -p noted-core worker::tests::ac2_4` | Restart recovers `transcribing -> recorded` and transcribes once without duplicates | yes |
| AC-3.1 | `cargo test -p noted-core store::tests::day_filter` | Day range returns only that day's notes newest first | yes |
| AC-3.2 | `cargo test -p noted-core store::tests::fts5_search` + `walking_skeleton` | FTS5 matches keywords across days with timestamps | yes |
| AC-3.3 | `cargo test -p noted-core store::tests::fts5_search` | Updating `edited_text` removes old terms and indexes new terms immediately | yes |
| AC-3.4 | `cargo test -p noted-core store::tests::malformed_fts5_query` | Malformed FTS5 inputs (`C++ "unclosed" OR *`, `NEAR/5`) sanitized cleanly | yes |
| AC-4.1 | `cargo test -p noted-core models::tests::ac4_1` + Chrome `<dialog>` check | Reports `installed = false`, byte size / remote `Content-Length`, no auto-download | yes |
| AC-4.2 | `cargo test -p noted-core models::tests::ac4_2` | Verified SHA-256 download atomically renames `.part` to final file | yes |
| AC-4.3 | `cargo test -p noted-core models::tests::ac4_3` | Bad checksum cleans `.part` and leaves no final file; path traversal rejected | yes |
| ADV-1.a | `cargo test -p noted-core adv1_silence_wav_and_invalid_sample_rate` | Silent WAV = 0 rows; 44.1 kHz stereo WAV rejected with `InvalidInput` | yes |
| ADV-2.a | `cargo test -p noted-core adv2_concurrent_workers_claim_each_note_once` | 4 concurrent workers over 8 queued notes process each exactly once (8 total calls) | yes |

- **System scenario:** PASS (`sprint1_system_scenario_end_to_end`)
- **Suite:** `cargo test -p noted-core` -> 18 passed, 0 failed (`15` unit + `3` integration)
- **Lint:** `cargo clippy -p noted-core --all-targets -- -D warnings` -> 0 warnings, exit 0
- **UI & Design Check:** `impeccable detect --json noted-desktop/ui/index.html` -> `[]`; headless Chrome verify -> 0 console errors
- **Untested on this host:** Native Linux GUI binary link (`cargo tauri dev` / `cargo tauri build` in `src-tauri`) because `libwebkit2gtk-4.1-dev` and `libasound2-dev` are not installed on this machine (install one-liner documented in `noted-desktop/README.md`).
