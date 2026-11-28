//! In-panel chat model switch (S1/T1 of `odd/tasks/panel-chat-model.md`).
//!
//! - `GET /api/agent/model` -> 200 `{"model": string, "suggestions": string[]}`
//! - `PATCH /api/agent/model` with `{"model": string}` -> 200, same shape, on
//!   success; the new model applies to the next agent turn and is persisted
//!   atomically under the data directory.
//! - Invalid, empty or malformed model -> 400 `{"error":"invalid_model"}` and
//!   no state change.
//!
//! `POST /api/agent/chat` and `/api/agent/chat/turns` are untouched: they read
//! the active model from the shared registry at turn time.

use axum::Json;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::state::AppState;
use crate::state::app_state::agent_model_registry::{AgentModelRegistry, SetModelError};

/// The 200 body of both endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelResponse {
    pub model: String,
    pub suggestions: Vec<String>,
}

impl ModelResponse {
    fn from_registry(registry: &AgentModelRegistry) -> Self {
        Self {
            model: registry.active_model(),
            suggestions: registry.suggestions(),
        }
    }
}

/// `GET /api/agent/model`: active model plus the curated suggestions.
pub async fn get_model(State(state): State<AppState>) -> Json<ModelResponse> {
    Json(ModelResponse::from_registry(&state.agent_model_registry))
}

#[derive(Debug, Deserialize)]
struct SetModelPayload {
    model: String,
}

/// The exact 400 body for any invalid/empty/malformed model.
fn invalid_model_response() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": "invalid_model" })),
    )
        .into_response()
}

/// `PATCH /api/agent/model`: validate, persist and activate a new model.
///
/// The body is parsed by hand (not via the `Json` extractor) so that every
/// malformed payload — broken JSON, missing `model`, non-string `model` —
/// answers with the same fixed 400 `{"error":"invalid_model"}` body.
pub async fn set_model(State(state): State<AppState>, request: Request) -> Response {
    let bytes = match axum::body::to_bytes(request.into_body(), 8 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => return invalid_model_response(),
    };
    let payload: SetModelPayload = match serde_json::from_slice(&bytes) {
        Ok(payload) => payload,
        Err(_) => return invalid_model_response(),
    };

    match state.agent_model_registry.set_model(&payload.model) {
        Ok(_) => (
            StatusCode::OK,
            Json(ModelResponse::from_registry(&state.agent_model_registry)),
        )
            .into_response(),
        Err(SetModelError::InvalidModel) => invalid_model_response(),
        Err(SetModelError::Persist(message)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "model_persist_failed", "message": message })),
        )
            .into_response(),
    }
}
