use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

use shirley_show::config::Config;
use shirley_show::domain::agent_message::CompletionResponse;
use shirley_show::infra::filesystem::LocalAudioStorage;
use shirley_show::infra::sqlite::{init_pool, migrate_pool};
use shirley_show::ports::chat_completion_provider::{ChatCompletionProvider, CompletionRequest};
use shirley_show::router::create_router;
use shirley_show::state::AppState;
use shirley_show::use_cases::agent_chat::AgentLimits;

#[derive(Clone)]
struct MockProvider {
    response: CompletionResponse,
}

impl ChatCompletionProvider for MockProvider {
    fn complete(
        &self,
        _request: CompletionRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        CompletionResponse,
                        shirley_show::infra::groq::error::ProviderError,
                    >,
                > + Send,
        >,
    > {
        let resp = self.response.clone();
        Box::pin(async move { Ok(resp) })
    }
}

fn setup_app_with_provider(response: CompletionResponse) -> (axum::Router, TempDir) {
    let temp_dir = TempDir::new().expect("create temp dir");
    let audio_dir = temp_dir.path().join("audio");
    std::fs::create_dir_all(audio_dir.join("files")).unwrap();
    std::fs::create_dir_all(audio_dir.join("staging")).unwrap();
    let db_path = temp_dir.path().join("test.sqlite3");
    let pool = init_pool(db_path.to_str().unwrap()).unwrap();
    migrate_pool(&pool).unwrap();
    let config = Config {
        bind_addr: "127.0.0.1:3000".parse().unwrap(),
        data_dir: temp_dir.path().join("data"),
        frontend_dir: temp_dir.path().join("frontend"),
        groq: Default::default(),
        yt_dlp_bin: None,
        yt_cookies_path: temp_dir.path().join("yt-cookies.txt"),
        yt_proxy: None,
        agent_timeout_secs: 120,
        separation_timeout_secs: 600,
        remote_separation_timeout_secs: 1500,
        surface: shirley_show::config::SurfaceConfig::new(None, None),
    };
    std::fs::create_dir_all(&config.data_dir).unwrap();
    std::fs::create_dir_all(&config.frontend_dir).unwrap();
    let storage = Arc::new(LocalAudioStorage::new(audio_dir));
    let staged_audio_registry =
        Arc::new(shirley_show::state::staged_audio_registry::StagedAudioRegistry::new());
    let youtube_downloader = Arc::new(shirley_show::infra::youtube::ProcessYoutubeDownloader::new(
        shirley_show::infra::youtube::ProcessYoutubeDownloaderConfig::default(),
    ));
    let state = AppState::new_with_all_components_and_config(
        pool,
        storage,
        staged_audio_registry,
        youtube_downloader,
        &config,
    );
    let provider = Arc::new(MockProvider { response });
    let state = state.with_agent_provider(
        Some(provider),
        AgentLimits::default(),
        "openai/gpt-oss-120b".to_string(),
    );
    (create_router(state), temp_dir)
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        panic!(
            "body is not JSON: {}",
            String::from_utf8_lossy(&bytes)
        )
    })
}

#[tokio::test]
async fn sync_chat_exchange_is_persisted_and_readable() {
    let (app, _tmp) = setup_app_with_provider(CompletionResponse {
        content: Some("¡Hola! Soy Ressy.".to_string()),
        tool_calls: vec![],
    });

    let req = Request::builder()
        .method("POST")
        .uri("/api/agent/chat")
        .header(header::CONTENT_TYPE, "application/json")
        .body(
            Body::from(
                json!({
                    "message": "Hola Ressy, prueba de persistencia",
                    "conversation_id": "conv-sync-1"
                })
                .to_string(),
            ),
        )
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // Consume the streamed body fully: the handler persists the assistant
    // reply before writing it, so a drained body implies a stored exchange.
    let _ = response.into_body().collect().await.unwrap();

    let req = Request::builder()
        .method("GET")
        .uri("/api/agent/conversations")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let list = body_json(response).await;
    let conversations = list["conversations"].as_array().expect("conversations array");
    assert_eq!(conversations.len(), 1);
    assert_eq!(conversations[0]["id"], "conv-sync-1");
    assert_eq!(conversations[0]["message_count"], 2);
    assert_eq!(conversations[0]["last_role"], "assistant");

    let req = Request::builder()
        .method("GET")
        .uri("/api/agent/conversations/conv-sync-1/messages")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let detail = body_json(response).await;
    let messages = detail["messages"].as_array().expect("messages array");
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(
        messages[0]["content"],
        "Hola Ressy, prueba de persistencia"
    );
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[1]["content"], "¡Hola! Soy Ressy.");
}

#[tokio::test]
async fn async_turn_exchange_is_persisted_and_unknown_conversation_404s() {
    let (app, _tmp) = setup_app_with_provider(CompletionResponse {
        content: Some("Respuesta async.".to_string()),
        tool_calls: vec![],
    });

    let req = Request::builder()
        .method("POST")
        .uri("/api/agent/chat/turns")
        .header(header::CONTENT_TYPE, "application/json")
        .body(
            Body::from(
                json!({
                    "message": "Pregunta async de persistencia",
                    "conversation_id": "conv-async-1"
                })
                .to_string(),
            ),
        )
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let started = body_json(response).await;
    let turn_id = started["turn_id"].as_str().expect("turn_id").to_string();

    // Poll until the turn finishes.
    for _ in 0..100 {
        let req = Request::builder()
            .method("GET")
            .uri(format!("/api/agent/chat/turns/{turn_id}"))
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let snap = body_json(response).await;
        if snap["status"] == "done" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let req = Request::builder()
        .method("GET")
        .uri("/api/agent/conversations/conv-async-1/messages")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let detail = body_json(response).await;
    let messages = detail["messages"].as_array().expect("messages array");
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["content"], "Pregunta async de persistencia");
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[1]["content"], "Respuesta async.");

    let req = Request::builder()
        .method("GET")
        .uri("/api/agent/conversations/no-existe/messages")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = body_json(response).await;
    assert_eq!(body["error"], "conversation_not_found");
}
