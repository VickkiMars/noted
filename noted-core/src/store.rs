use crate::types::{AppSettings, Category, CoreError, CoreResult, Note, NoteStatus};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Clone)]
pub struct NoteStore {
    conn: Arc<Mutex<Connection>>,
}

impl NoteStore {
    pub fn open(path: &Path) -> CoreResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> CoreResult<Self> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS notes (
                id TEXT PRIMARY KEY,
                started_at INTEGER NOT NULL,
                duration_ms INTEGER NOT NULL,
                audio_path TEXT,
                raw_text TEXT NOT NULL DEFAULT '',
                edited_text TEXT,
                category TEXT NOT NULL DEFAULT 'idea',
                status TEXT NOT NULL,
                error_message TEXT,
                waveform_json TEXT NOT NULL DEFAULT '[]',
                embedding_blob BLOB,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_notes_started_at ON notes(started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_notes_status ON notes(status, created_at ASC);

            CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
                note_id UNINDEXED,
                content,
                tokenize = 'unicode61'
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn insert_recorded_note(
        &self,
        started_at: i64,
        duration_ms: i64,
        audio_path: &str,
        category: Category,
        waveform: &[u8],
    ) -> CoreResult<Note> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let waveform_json = serde_json::to_string(waveform)
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;

        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute(
            "INSERT INTO notes (id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, '', NULL, ?5, 'recorded', NULL, ?6, ?7, ?7)",
            params![id, started_at, duration_ms, audio_path, category.as_str(), waveform_json, now],
        )?;

        Ok(Note {
            id,
            started_at,
            duration_ms,
            audio_path: Some(audio_path.to_string()),
            raw_text: String::new(),
            edited_text: None,
            category,
            status: NoteStatus::Recorded,
            error_message: None,
            waveform: waveform.to_vec(),
        })
    }

    pub fn insert_transcribed_note(
        &self,
        started_at: i64,
        duration_ms: i64,
        raw_text: &str,
        category: Category,
        waveform: &[u8],
    ) -> CoreResult<Note> {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("note text cannot be empty".into()));
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let waveform_json = serde_json::to_string(waveform)
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;

        let mut conn = self.conn.lock().expect("db lock poisoned");
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO notes (id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, NULL, ?4, NULL, ?5, 'transcribed', NULL, ?6, ?7, ?7)",
            params![id, started_at, duration_ms, trimmed, category.as_str(), waveform_json, now],
        )?;
        sync_fts(&tx, &id, trimmed)?;
        tx.commit()?;

        Ok(Note {
            id,
            started_at,
            duration_ms,
            audio_path: None,
            raw_text: trimmed.to_string(),
            edited_text: None,
            category,
            status: NoteStatus::Transcribed,
            error_message: None,
            waveform: waveform.to_vec(),
        })
    }

    pub fn get_note(&self, id: &str) -> CoreResult<Option<Note>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json
             FROM notes WHERE id = ?1",
        )?;
        stmt.query_row(params![id], row_to_note)
            .optional()
            .map_err(CoreError::Db)
    }

    pub fn list_notes(
        &self,
        day_start_ms: Option<i64>,
        day_end_ms: Option<i64>,
        category: Option<Category>,
    ) -> CoreResult<Vec<Note>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut sql = String::from(
            "SELECT id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json
             FROM notes WHERE 1=1",
        );
        let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(start) = day_start_ms {
            sql.push_str(" AND started_at >= ?");
            bind_values.push(start.into());
        }
        if let Some(end) = day_end_ms {
            sql.push_str(" AND started_at < ?");
            bind_values.push(end.into());
        }
        if let Some(cat) = category {
            sql.push_str(" AND category = ?");
            bind_values.push(cat.as_str().to_string().into());
        }
        sql.push_str(" ORDER BY started_at DESC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_values), row_to_note)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn search_notes(
        &self,
        query: &str,
        category: Option<Category>,
        limit: usize,
    ) -> CoreResult<Vec<Note>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut all = self.list_notes(None, None, category)?;
            all.truncate(limit);
            return Ok(all);
        }

        let Some(fts_expr) = sanitize_fts_query(trimmed) else {
            return Ok(Vec::new());
        };

        let conn = self.conn.lock().expect("db lock poisoned");
        let mut sql = String::from(
            "SELECT n.id, n.started_at, n.duration_ms, n.audio_path, n.raw_text, n.edited_text, n.category, n.status, n.error_message, n.waveform_json
             FROM notes_fts f
             JOIN notes n ON n.id = f.note_id
             WHERE notes_fts MATCH ?",
        );
        let mut bind_values: Vec<rusqlite::types::Value> = vec![fts_expr.into()];
        if let Some(cat) = category {
            sql.push_str(" AND n.category = ?");
            bind_values.push(cat.as_str().to_string().into());
        }
        sql.push_str(" ORDER BY bm25(notes_fts) ASC, n.started_at DESC LIMIT ?");
        bind_values.push((limit as i64).into());

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_values), row_to_note)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn update_note(
        &self,
        id: &str,
        edited_text: Option<String>,
        category: Option<Category>,
    ) -> CoreResult<Note> {
        let now = Utc::now().timestamp_millis();
        let mut conn = self.conn.lock().expect("db lock poisoned");
        let tx = conn.transaction()?;

        let existing: Option<Note> = tx
            .prepare(
                "SELECT id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json
                 FROM notes WHERE id = ?1",
            )?
            .query_row(params![id], row_to_note)
            .optional()?;

        let mut note = existing.ok_or_else(|| CoreError::NotFound(format!("note {id}")))?;
        if let Some(text) = edited_text {
            let trimmed = text.trim().to_string();
            note.edited_text = if trimmed.is_empty() { None } else { Some(trimmed) };
        }
        if let Some(cat) = category {
            note.category = cat;
        }

        tx.execute(
            "UPDATE notes SET edited_text = ?1, category = ?2, updated_at = ?3 WHERE id = ?4",
            params![note.edited_text, note.category.as_str(), now, id],
        )?;

        let effective = note.edited_text.as_deref().unwrap_or(&note.raw_text);
        sync_fts(&tx, id, effective)?;
        tx.commit()?;
        Ok(note)
    }

    /// Crash recovery on startup: any note interrupted mid-transcription returns to `recorded`.
    pub fn recover_interrupted_jobs(&self) -> CoreResult<usize> {
        let now = Utc::now().timestamp_millis();
        let conn = self.conn.lock().expect("db lock poisoned");
        let changed = conn.execute(
            "UPDATE notes SET status = 'recorded', updated_at = ?1 WHERE status = 'transcribing'",
            params![now],
        )?;
        Ok(changed)
    }

    /// Atomically claims the oldest `recorded` or `denoised` note for transcription.
    pub fn claim_next_pending_note(&self) -> CoreResult<Option<Note>> {
        let now = Utc::now().timestamp_millis();
        let mut conn = self.conn.lock().expect("db lock poisoned");
        let tx = conn.transaction()?;

        let candidate: Option<Note> = tx
            .prepare(
                "SELECT id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json
                 FROM notes
                 WHERE status IN ('recorded', 'denoised')
                 ORDER BY created_at ASC
                 LIMIT 1",
            )?
            .query_row([], row_to_note)
            .optional()?;

        let Some(mut note) = candidate else {
            tx.commit()?;
            return Ok(None);
        };

        tx.execute(
            "UPDATE notes SET status = 'transcribing', updated_at = ?1 WHERE id = ?2",
            params![now, note.id],
        )?;
        tx.commit()?;
        note.status = NoteStatus::Transcribing;
        Ok(Some(note))
    }

    pub fn mark_transcribed(
        &self,
        id: &str,
        raw_text: &str,
        clear_audio_path: bool,
    ) -> CoreResult<Note> {
        let now = Utc::now().timestamp_millis();
        let trimmed = raw_text.trim();
        let mut conn = self.conn.lock().expect("db lock poisoned");
        let tx = conn.transaction()?;

        let changed = if clear_audio_path {
            tx.execute(
                "UPDATE notes SET raw_text = ?1, status = 'transcribed', error_message = NULL, audio_path = NULL, updated_at = ?2 WHERE id = ?3",
                params![trimmed, now, id],
            )?
        } else {
            tx.execute(
                "UPDATE notes SET raw_text = ?1, status = 'transcribed', error_message = NULL, updated_at = ?2 WHERE id = ?3",
                params![trimmed, now, id],
            )?
        };
        if changed == 0 {
            return Err(CoreError::NotFound(format!("note {id}")));
        }

        let note = tx
            .prepare(
                "SELECT id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json
                 FROM notes WHERE id = ?1",
            )?
            .query_row(params![id], row_to_note)?;

        let effective = note.edited_text.as_deref().unwrap_or(&note.raw_text);
        sync_fts(&tx, id, effective)?;
        tx.commit()?;
        Ok(note)
    }

    pub fn mark_failed(&self, id: &str, error_message: &str) -> CoreResult<Note> {
        let now = Utc::now().timestamp_millis();
        let conn = self.conn.lock().expect("db lock poisoned");
        let changed = conn.execute(
            "UPDATE notes SET status = 'failed', error_message = ?1, updated_at = ?2 WHERE id = ?3",
            params![error_message, now, id],
        )?;
        if changed == 0 {
            return Err(CoreError::NotFound(format!("note {id}")));
        }
        let note = conn
            .prepare(
                "SELECT id, started_at, duration_ms, audio_path, raw_text, edited_text, category, status, error_message, waveform_json
                 FROM notes WHERE id = ?1",
            )?
            .query_row(params![id], row_to_note)?;
        Ok(note)
    }

    pub fn retry_failed_notes(&self) -> CoreResult<usize> {
        let now = Utc::now().timestamp_millis();
        let conn = self.conn.lock().expect("db lock poisoned");
        let count = conn.execute(
            "UPDATE notes SET status = 'recorded', error_message = NULL, updated_at = ?1 WHERE status = 'failed'",
            params![now],
        )?;
        Ok(count)
    }

    pub fn get_settings(&self) -> CoreResult<AppSettings> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut settings = AppSettings::default();
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        for row in rows {
            let (k, v) = row?;
            let b = v == "true";
            match k.as_str() {
                "keep_audio_after_transcription" => settings.keep_audio_after_transcription = b,
                "enable_denoiser" => settings.enable_denoiser = b,
                "wake_word_enabled" => settings.wake_word_enabled = b,
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn update_settings(&self, settings: &AppSettings) -> CoreResult<AppSettings> {
        let mut conn = self.conn.lock().expect("db lock poisoned");
        let tx = conn.transaction()?;
        for (k, v) in [
            ("keep_audio_after_transcription", settings.keep_audio_after_transcription),
            ("enable_denoiser", settings.enable_denoiser),
            ("wake_word_enabled", settings.wake_word_enabled),
        ] {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, if v { "true" } else { "false" }],
            )?;
        }
        tx.commit()?;
        Ok(settings.clone())
    }
}

fn sync_fts(tx: &rusqlite::Transaction<'_>, note_id: &str, content: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM notes_fts WHERE note_id = ?1", params![note_id])?;
    if !content.trim().is_empty() {
        tx.execute(
            "INSERT INTO notes_fts (note_id, content) VALUES (?1, ?2)",
            params![note_id, content],
        )?;
    }
    Ok(())
}

/// Converts arbitrary user input into a safe FTS5 MATCH expression by extracting
/// alphanumeric tokens and quoting each as a prefix query (`"token"*`).
pub fn sanitize_fts_query(raw: &str) -> Option<String> {
    let raw_tokens: Vec<&str> = raw
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|t| t.trim_matches('\''))
        .filter(|t| !t.is_empty())
        .collect();

    let non_op: Vec<&str> = raw_tokens
        .iter()
        .copied()
        .filter(|t| !matches!(*t, "AND" | "OR" | "NOT" | "NEAR"))
        .collect();

    let chosen = if non_op.is_empty() { raw_tokens } else { non_op };
    if chosen.is_empty() {
        None
    } else {
        Some(
            chosen
                .into_iter()
                .map(|t| format!("\"{}\"*", t.replace('"', "")))
                .collect::<Vec<_>>()
                .join(" AND "),
        )
    }
}

fn row_to_note(row: &rusqlite::Row<'_>) -> rusqlite::Result<Note> {
    let cat_str: String = row.get(6)?;
    let status_str: String = row.get(7)?;
    let wf_str: String = row.get(9)?;
    let category = Category::parse(&cat_str).unwrap_or(Category::Idea);
    let status = NoteStatus::parse(&status_str).unwrap_or(NoteStatus::Recorded);
    let waveform: Vec<u8> = serde_json::from_str(&wf_str).unwrap_or_default();

    Ok(Note {
        id: row.get(0)?,
        started_at: row.get(1)?,
        duration_ms: row.get(2)?,
        audio_path: row.get(3)?,
        raw_text: row.get(4)?,
        edited_text: row.get(5)?,
        category,
        status,
        error_message: row.get(8)?,
        waveform,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_filter_returns_only_matching_day_newest_first() {
        let store = NoteStore::open_in_memory().unwrap();
        let day1_start = 1_700_000_000_000i64;
        let day2_start = day1_start + 86_400_000;

        store
            .insert_transcribed_note(day1_start + 1_000, 10_000, "Day one earlier", Category::Idea, &[30, 60])
            .unwrap();
        store
            .insert_transcribed_note(day1_start + 5_000, 12_000, "Day one later", Category::Call, &[40, 70])
            .unwrap();
        store
            .insert_transcribed_note(day2_start + 2_000, 9_000, "Day two note", Category::Craft, &[50, 80])
            .unwrap();

        let day1 = store.list_notes(Some(day1_start), Some(day2_start), None).unwrap();
        assert_eq!(day1.len(), 2);
        assert_eq!(day1[0].raw_text, "Day one later");
        assert_eq!(day1[1].raw_text, "Day one earlier");

        let day1_calls = store
            .list_notes(Some(day1_start), Some(day2_start), Some(Category::Call))
            .unwrap();
        assert_eq!(day1_calls.len(), 1);
        assert_eq!(day1_calls[0].raw_text, "Day one later");
    }

    #[test]
    fn fts5_search_matches_across_days_and_updates_on_edit() {
        let store = NoteStore::open_in_memory().unwrap();
        let n1 = store
            .insert_transcribed_note(
                1_700_000_001_000,
                14_000,
                "Try matte iron oxide slip over raw stoneware",
                Category::Idea,
                &[],
            )
            .unwrap();
        store
            .insert_transcribed_note(
                1_700_090_001_000,
                19_000,
                "Call Sam about north-facing studio lease",
                Category::Call,
                &[],
            )
            .unwrap();

        let hits = store.search_notes("stoneware", None, 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, n1.id);

        // Edit text: old word removed, new word indexed
        store
            .update_note(&n1.id, Some("Porcelain glaze with cobalt rim".into()), None)
            .unwrap();
        assert!(store.search_notes("stoneware", None, 10).unwrap().is_empty());
        let updated_hits = store.search_notes("cobalt", None, 10).unwrap();
        assert_eq!(updated_hits.len(), 1);
        assert_eq!(updated_hits[0].id, n1.id);
    }

    #[test]
    fn malformed_fts5_query_is_sanitized_without_sql_error() {
        let store = NoteStore::open_in_memory().unwrap();
        store
            .insert_transcribed_note(1_700_000_000_000, 8_000, "C language notes and Sam", Category::Studio, &[])
            .unwrap();

        for nasty in [
            "C++ \"unclosed\" OR *",
            "\"\"\" --- *** NEAR/5 ()",
            "Sam\" OR NOT *:",
            "***",
        ] {
            let res = store.search_notes(nasty, None, 10);
            assert!(res.is_ok(), "query {nasty:?} failed: {:?}", res.err());
        }
        let sam_hits = store.search_notes("Sam\" OR *", None, 10).unwrap();
        assert_eq!(sam_hits.len(), 1);
    }

    #[test]
    fn settings_persist_and_default_to_keeping_audio() {
        let store = NoteStore::open_in_memory().unwrap();
        let initial = store.get_settings().unwrap();
        assert!(initial.keep_audio_after_transcription);
        assert!(!initial.enable_denoiser);

        let updated = AppSettings {
            keep_audio_after_transcription: false,
            enable_denoiser: true,
            wake_word_enabled: false,
        };
        store.update_settings(&updated).unwrap();
        assert_eq!(store.get_settings().unwrap(), updated);
    }
}
