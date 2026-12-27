//! Read endpoints for the persisted chat history (diagnostics).
//!
//! Panel-surface only, like the rest of `/api/agent/*`. These let the
//! operator see exactly what the client asked and what the assistant
//! answered — including turns that ended in a timeout notice.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use crate::error::AppError;
use crate::infra::sqlite::chat_history;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ListConversationsQuery {
    pub limit: Option<i64>,
}

pub async fn list_conversations(
    State(state): State<AppState>,
    Query(query): Query<ListConversationsQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    match chat_history::list_conversations(&state.pool, limit) {
        Ok(rows) => Json(json!({ "conversations": rows })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.code() })),
        )
            .into_response(),
    }
}

pub async fn get_conversation_messages(
    State(state): State<AppState>,
    Path(conversation_id): Path<String>,
) -> Response {
    match chat_history::conversation_exists(&state.pool, &conversation_id) {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "conversation_not_found" })),
            )
                .into_response();
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.code() })),
            )
                .into_response();
        }
    }
    match chat_history::list_messages(&state.pool, &conversation_id) {
        Ok(rows) => Json(json!({
            "conversation_id": conversation_id,
            "messages": rows,
        }))
        .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.code() })),
        )
            .into_response(),
    }
}
