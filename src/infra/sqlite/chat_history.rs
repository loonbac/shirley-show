//! Server-side chat history.
//!
//! The panel chat used to live only in the browser, which made the client's
//! failures impossible to diagnose after the fact. Every completed exchange
//! (user message + assistant reply, with the notice code when a turn ended
//! in a timeout/error) is now persisted here so the operator can read what
//! the client actually saw. Async turn outcomes are recorded alongside.

use chrono::Utc;
use rusqlite::params;
use serde::Serialize;

use crate::error::AppError;
use crate::infra::sqlite::connect::DbPool;

fn db_err(e: impl std::fmt::Display) -> AppError {
    AppError::Database(format!("chat history: {e}"))
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatConversationSummary {
    pub id: String,
    pub presentation_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub message_count: i64,
    pub last_role: Option<String>,
    pub last_preview: Option<String>,
    pub last_notice_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessageRow {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub notice_code: Option<String>,
    pub created_at: String,
}

/// Append one message, creating/updating its conversation row in the same
/// transaction. A non-empty `presentation_id` sticks to the conversation.
pub fn append_message(
    pool: &DbPool,
    conversation_id: &str,
    presentation_id: Option<&str>,
    role: &str,
    content: &str,
    notice_code: Option<&str>,
) -> Result<(), AppError> {
    let mut conn = pool.get().map_err(db_err)?;
    let tx = conn.transaction().map_err(db_err)?;
    let ts = now();
    tx.execute(
        "INSERT INTO chat_conversations (id, presentation_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT(id) DO UPDATE SET
             updated_at = excluded.updated_at,
             presentation_id = COALESCE(chat_conversations.presentation_id, excluded.presentation_id)",
        params![conversation_id, presentation_id, ts],
    )
    .map_err(db_err)?;
    tx.execute(
        "INSERT INTO chat_messages (conversation_id, role, content, notice_code, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![conversation_id, role, content, notice_code, ts],
    )
    .map_err(db_err)?;
    tx.commit().map_err(db_err)
}

/// Record the outcome of an async turn (upserted by turn id).
pub fn record_turn(
    pool: &DbPool,
    turn_id: &str,
    conversation_id: &str,
    status: &str,
    stage: Option<&str>,
    error_code: Option<&str>,
    elapsed_ms: Option<i64>,
) -> Result<(), AppError> {
    let conn = pool.get().map_err(db_err)?;
    let ts = now();
    conn.execute(
        "INSERT INTO chat_turns (turn_id, conversation_id, status, stage, error_code, elapsed_ms, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT(turn_id) DO UPDATE SET
             status = excluded.status,
             stage = excluded.stage,
             error_code = excluded.error_code,
             elapsed_ms = excluded.elapsed_ms,
             updated_at = excluded.updated_at",
        params![turn_id, conversation_id, status, stage, error_code, elapsed_ms, ts],
    )
    .map_err(db_err)?;
    Ok(())
}

pub fn conversation_exists(pool: &DbPool, conversation_id: &str) -> Result<bool, AppError> {
    let conn = pool.get().map_err(db_err)?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chat_conversations WHERE id = ?1",
            params![conversation_id],
            |row| row.get(0),
        )
        .map_err(db_err)?;
    Ok(count > 0)
}

pub fn list_conversations(pool: &DbPool, limit: i64) -> Result<Vec<ChatConversationSummary>, AppError> {
    let conn = pool.get().map_err(db_err)?;
    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.presentation_id, c.created_at, c.updated_at,
                    (SELECT COUNT(*) FROM chat_messages m WHERE m.conversation_id = c.id),
                    (SELECT role FROM chat_messages m WHERE m.conversation_id = c.id ORDER BY m.id DESC LIMIT 1),
                    (SELECT substr(content, 1, 160) FROM chat_messages m WHERE m.conversation_id = c.id ORDER BY m.id DESC LIMIT 1),
                    (SELECT notice_code FROM chat_messages m WHERE m.conversation_id = c.id ORDER BY m.id DESC LIMIT 1)
             FROM chat_conversations c
             ORDER BY c.updated_at DESC, c.id DESC
             LIMIT ?1",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![limit], |row| {
            Ok(ChatConversationSummary {
                id: row.get(0)?,
                presentation_id: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
                message_count: row.get(4)?,
                last_role: row.get(5)?,
                last_preview: row.get(6)?,
                last_notice_code: row.get(7)?,
            })
        })
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

pub fn list_messages(pool: &DbPool, conversation_id: &str) -> Result<Vec<ChatMessageRow>, AppError> {
    let conn = pool.get().map_err(db_err)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, role, content, notice_code, created_at
             FROM chat_messages WHERE conversation_id = ?1 ORDER BY id ASC",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![conversation_id], |row| {
            Ok(ChatMessageRow {
                id: row.get(0)?,
                role: row.get(1)?,
                content: row.get(2)?,
                notice_code: row.get(3)?,
                created_at: row.get(4)?,
            })
        })
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}
