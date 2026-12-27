//! Async agent chat turns (shared contract B, S6/S7 of `odd/tasks/global-agent-chat.md`).
//!
//! - `POST /api/agent/chat/turns`: same body/parsing and same validation errors
//!   as `POST /api/agent/chat`; otherwise answers `202 {"turn_id","status":"running"}`
//!   immediately and keeps the turn running server-side.
//! - `GET /api/agent/chat/turns/{turn_id}`: status, elapsed time, progress
//!   stages, and the exact sync response (or sync error) once finished.
//!   Unknown or expired turns answer `404 {"error":"turn_not_found"}`.
//!
//! `POST /api/agent/chat` itself is unchanged.

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::error::AppError;
use crate::handlers::agent::chat::{ChatParseOutcome, parse_chat_request, parse_timeout_response};
use crate::state::AppState;
use crate::use_cases::agent_turns;

pub async fn start_turn(
    State(state): State<AppState>,
    request: Request,
) -> Result<Response, AppError> {
    // Identical parsing/validation as the sync endpoint: same status and body on
    // every validation error (and on the 30 s parse deadline).
    let parsed_request = match parse_chat_request(&state, request).await {
        Ok(ChatParseOutcome::Ready(p)) => p,
        Ok(ChatParseOutcome::TimedOut) => return Ok(parse_timeout_response()),
        Err(err) => return Err(err),
    };

    let mut input = parsed_request.input;
    // Same session/conversation wiring as the sync handler: a missing session_id
    // gets an ephemeral UUID, and a pending destructive action is taken once for
    // this conversation.
    let session_id = parsed_request
        .session_id
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let conversation_id = input
        .conversation_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let pending_action = state.destructive_registry.take(&conversation_id);
    input.conversation_id = Some(conversation_id);
    input.pending_destructive_action = pending_action;

    let turn = state.agent_turns.create();
    agent_turns::run_turn(state.agent_chat.clone(), turn.clone(), input, session_id, state.pool.clone());

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "turn_id": turn.id,
            "status": "running",
        })),
    )
        .into_response())
}

pub async fn get_turn(State(state): State<AppState>, Path(turn_id): Path<String>) -> Response {
    match state.agent_turns.get(&turn_id) {
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "turn_not_found" })),
        )
            .into_response(),
        Some(turn) => Json(turn.snapshot()).into_response(),
    }
}
