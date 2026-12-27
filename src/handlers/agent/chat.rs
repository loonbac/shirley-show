use axum::body::Body;
use axum::extract::{FromRequest, Multipart, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::domain::agent_tool::AgentNotice;
use crate::error::AppError;
use crate::handlers::agent::json_request::{
    ParsedAgentChatRequest, parse_and_validate_json_request,
};
use crate::handlers::agent::multipart_request::parse_and_validate_multipart_request;
use crate::state::AppState;
use crate::use_cases::agent_chat::AgentChatOutput;

/// Outcome of parsing a chat request body (shared by the sync and async endpoints).
pub enum ChatParseOutcome {
    /// Body parsed and validated; the turn can run.
    Ready(ParsedAgentChatRequest),
    /// The body took longer than the 30 s parse deadline.
    TimedOut,
}

/// Parses and validates the request exactly once for both chat endpoints:
/// `POST /api/agent/chat` (sync) and `POST /api/agent/chat/turns` (async) accept
/// the same bodies (JSON and multipart) and must answer the same validation
/// errors with the same status and body.
pub async fn parse_chat_request(
    state: &AppState,
    request: Request,
) -> Result<ChatParseOutcome, AppError> {
    let start_time = tokio::time::Instant::now();
    let parse_deadline = start_time + std::time::Duration::from_secs(30);

    let parse_result = tokio::time::timeout_at(parse_deadline, async {
        let content_type = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .unwrap_or("")
            .to_string();

        if content_type.starts_with("application/json") {
            let bytes = axum::body::to_bytes(request.into_body(), 33 * 1024 * 1024)
                .await
                .map_err(|e| {
                    AppError::bad_request(
                        "invalid_request",
                        format!("Error de lectura de body: {e}"),
                    )
                })?;
            parse_and_validate_json_request(&bytes)
        } else if content_type.starts_with("multipart/form-data") {
            let multipart = Multipart::from_request(request, state)
                .await
                .map_err(|e| {
                    AppError::bad_request("invalid_request", format!("Error en multipart: {e}"))
                })?;
            parse_and_validate_multipart_request(multipart, state.storage.clone()).await
        } else {
            Err(AppError::unsupported_media_type(
                "unsupported_media_type",
                "Content-Type no soportado. Se requiere application/json o multipart/form-data.",
            ))
        }
    })
    .await;

    match parse_result {
        Ok(Ok(p)) => Ok(ChatParseOutcome::Ready(p)),
        Ok(Err(err)) => Err(err),
        Err(_) => Ok(ChatParseOutcome::TimedOut),
    }
}

/// The 200 body the sync endpoint streams when parsing exceeds the 30 s deadline.
/// The async endpoint answers with the same body so both stay indistinguishable
/// at parse time.
pub fn parse_timeout_response() -> Response {
    axum::Json(AgentChatOutput {
        message: "La solicitud tardó más del límite de tiempo (30 s) y fue cancelada."
            .to_string(),
        actions_taken: vec![],
        active_presentation_id: None,
        active_event_id: None,
        staged_audio_id: None,
        notice: Some(AgentNotice {
            code: "agent_timeout".to_string(),
            retryable: true,
        }),
        conversation_id: uuid::Uuid::new_v4().to_string(),
    })
    .into_response()
}

pub async fn chat(State(state): State<AppState>, request: Request) -> Result<Response, AppError> {
    let start_time = tokio::time::Instant::now();

    let parsed_request = match parse_chat_request(&state, request).await {
        Ok(ChatParseOutcome::Ready(p)) => p,
        Ok(ChatParseOutcome::TimedOut) => return Ok(parse_timeout_response()),
        Err(err) => return Err(err),
    };

    let mut input = parsed_request.input;
    // Si falta session_id en la solicitud, se genera un UUID efímero por request
    // (menos óptimo para la reutilización de prefix cache en Command Code / proveedores compatibles).
    let session_id = parsed_request
        .session_id
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let conversation_id = input
        .conversation_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let pending_action = state.destructive_registry.take(&conversation_id);
    input.conversation_id = Some(conversation_id.clone());
    input.pending_destructive_action = pending_action;

    let chat_pool = state.pool.clone();
    let user_text = input.message.clone();
    let user_presentation_id = input.presentation_id.clone();

    let (reader, mut writer) = tokio::io::duplex(16 * 1024);
    tokio::spawn(async move {
        // Cloudflare returns 524 when the origin produces no bytes during a long GPU job.
        // JSON permits leading whitespace, so periodic spaces safely keep the proxied
        // response alive without changing the frontend response contract.
        if writer.write_all(b" ").await.is_err() {
            return;
        }

        // Persist the exchange server-side (user first, assistant when the
        // execution resolves) so the client\'s turns can be read later for
        // diagnosis. Failures here never fail the chat response.
        if let Err(e) = crate::infra::sqlite::chat_history::append_message(
            &chat_pool,
            &conversation_id,
            user_presentation_id.as_deref(),
            "user",
            &user_text,
            None,
        ) {
            eprintln!("chat history user append failed: {e}");
        }

        let execution = crate::infra::groq::client::CURRENT_SESSION_ID.scope(
            session_id,
            state.agent_chat.execute_dynamic(input, start_time),
        );
        tokio::pin!(execution);

        let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(15));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        heartbeat.tick().await;

        loop {
            tokio::select! {
                mut output = &mut execution => {
                    if let Err(e) = crate::infra::sqlite::chat_history::append_message(
                        &chat_pool,
                        &conversation_id,
                        user_presentation_id.as_deref(),
                        "assistant",
                        &output.message,
                        output.notice.as_ref().map(|n| n.code.as_str()),
                    ) {
                        eprintln!("chat history assistant append failed: {e}");
                    }
                    output.conversation_id = conversation_id;
                    if let Ok(json) = serde_json::to_vec(&output) {
                        let _ = writer.write_all(&json).await;
                    }
                    let _ = writer.shutdown().await;
                    break;
                }
                _ = heartbeat.tick() => {
                    if writer.write_all(b" ").await.is_err() {
                        break;
                    }
                    let _ = writer.flush().await;
                }
            }
        }
    });

    let stream = ReaderStream::new(reader);
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .expect("valid agent response"))
}
