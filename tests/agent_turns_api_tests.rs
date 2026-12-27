//! Async agent turns (shared contract B, S6/S7 of `odd/tasks/global-agent-chat.md`).
//!
//! `POST /api/agent/chat/turns` accepts the same bodies as `POST /api/agent/chat`
//! and answers `202` right away; `GET /api/agent/chat/turns/{turn_id}` reports
//! status, elapsed time, progress stages and the exact sync response (or error)
//! once finished. Unknown/expired turns answer `404 {"error":"turn_not_found"}`.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

use shirley_show::config::Config;
use shirley_show::domain::agent_message::CompletionResponse;
use shirley_show::domain::agent_tool::ToolCall;
use shirley_show::domain::youtube_url::YouTubeUrl;
use shirley_show::infra::filesystem::LocalAudioStorage;
use shirley_show::infra::sqlite::{init_pool, migrate_pool};
use shirley_show::ports::chat_completion_provider::{ChatCompletionProvider, CompletionRequest};
use shirley_show::ports::show_item_reader::ShowItemReader;
use shirley_show::ports::youtube_downloader::{
    DownloadedYoutubeAudio, YoutubeDownloadTarget, YoutubeDownloader,
};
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

struct MultiStepMockProvider {
    responses: Arc<std::sync::Mutex<std::collections::VecDeque<CompletionResponse>>>,
}

impl MultiStepMockProvider {
    fn new(responses: Vec<CompletionResponse>) -> Self {
        Self {
            responses: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(
                responses,
            ))),
        }
    }
}

impl ChatCompletionProvider for MultiStepMockProvider {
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
        let next = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| CompletionResponse {
                content: Some("Final default".to_string()),
                tool_calls: vec![],
            });
        Box::pin(async move { Ok(next) })
    }
}

struct FakeYouTubeDownloader;

impl YoutubeDownloader for FakeYouTubeDownloader {
    fn download(
        &self,
        _url: YouTubeUrl,
        target: YoutubeDownloadTarget,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        DownloadedYoutubeAudio,
                        shirley_show::ports::youtube_downloader::YoutubeDownloadError,
                    >,
                > + Send,
        >,
    > {
        Box::pin(async move {
            let part = target.staging_dir.join(format!("{}.part", target.stage_id));
            std::fs::write(part, b"fake downloaded mp3").unwrap();
            Ok(DownloadedYoutubeAudio {
                title: "Video de la usuaria".to_string(),
                duration_secs: 120,
                size_bytes: 19,
            })
        })
    }
}

fn setup_test_app() -> (axum::Router, AppState, TempDir) {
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
        agent_timeout_secs: 120,
        separation_timeout_secs: 600,
        remote_separation_timeout_secs: 1500,
        yt_cookies_path: temp_dir.path().join("yt-cookies.txt"),
        yt_proxy: None,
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

    let app = create_router(state.clone());
    (app, state, temp_dir)
}

fn setup_app_with_provider(response: CompletionResponse) -> (axum::Router, AppState, TempDir) {
    let (_app, state, tmp) = setup_test_app();
    let provider = Arc::new(MockProvider { response });
    let state = state.with_agent_provider(
        Some(provider),
        AgentLimits::default(),
        "openai/gpt-oss-120b".to_string(),
    );
    let app = create_router(state.clone());
    (app, state, tmp)
}

async fn post_json(app: &axum::Router, uri: &str, payload: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&payload).unwrap()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    (status, json)
}

async fn get_turn(app: &axum::Router, turn_id: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("GET")
        .uri(format!("/api/agent/chat/turns/{turn_id}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    (status, json)
}

/// Polls a turn until it is no longer running (bounded wait).
async fn poll_until_finished(app: &axum::Router, turn_id: &str) -> Value {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let (status, json) = get_turn(app, turn_id).await;
        assert_eq!(status, StatusCode::OK, "GET turn must be 200 while stored: {json}");
        if json["status"] != "running" {
            return json;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "turn did not finish in time: {json}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn build_multipart(
    boundary: &str,
    fields: &[(&str, &str)],
    files: &[(&str, &str, &str, &[u8])],
) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, val) in fields {
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{}\"\r\n\r\n", name).as_bytes(),
        );
        body.extend_from_slice(val.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    for (field_name, filename, mime, data) in files {
        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                field_name, filename, mime
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    body
}

/// 202 right away, then the polled turn returns exactly the body the synchronous
/// endpoint returns for the same request, with the stages recorded.
#[tokio::test]
async fn test_turns_202_then_done_returns_exact_sync_body_with_stages() {
    let conversation_id = "conv-turns-sync-compare";
    let (app, _state, _tmp) = setup_app_with_provider(CompletionResponse {
        content: Some("¡Hola! Soy Ressy.".to_string()),
        tool_calls: vec![],
    });

    let payload = json!({
        "message": "Hola Ressy",
        "conversation_id": conversation_id,
    });

    // The async endpoint answers 202 immediately with a running turn.
    let (status, body) = post_json(&app, "/api/agent/chat/turns", payload.clone()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "async turn must answer 202: {body}");
    assert_eq!(body["status"], "running");
    let turn_id = body["turn_id"].as_str().unwrap().to_string();
    assert!(!turn_id.is_empty());

    // The sync endpoint answers 200 with its body for the same request.
    let (sync_status, sync_body) = post_json(&app, "/api/agent/chat", payload).await;
    assert_eq!(sync_status, StatusCode::OK);

    let turn = poll_until_finished(&app, &turn_id).await;
    assert_eq!(turn["turn_id"], turn_id);
    assert_eq!(turn["status"], "done");
    assert_eq!(
        turn["response"], sync_body,
        "the finished turn must return the exact sync 200 body"
    );
    assert!(turn["error"].is_null());
    assert!(turn["elapsed_ms"].as_u64().is_some());
    // Stages were recorded: at least the initial "thinking" stage.
    let stages = turn["stages"].as_array().unwrap();
    assert!(!stages.is_empty(), "stages must be recorded: {turn}");
    assert_eq!(stages[0]["stage"], "thinking");
    assert_eq!(stages[0]["label"], "Pensando");
    assert!(stages[0]["at_ms"].as_u64().is_some());
    assert_eq!(turn["stage"], "thinking");
    assert_eq!(turn["stage_label"], "Pensando");
}

/// Validation errors on the async endpoint must mirror the sync endpoint exactly
/// (same status and same body).
#[tokio::test]
async fn test_turns_validation_errors_mirror_sync_endpoint() {
    let (app, _state, _tmp) = setup_test_app();

    for payload in [
        json!({ "message": "   " }),
        json!({ "message": "a".repeat(32_001) }),
        json!({}),
    ] {
        let (sync_status, sync_body) = post_json(&app, "/api/agent/chat", payload.clone()).await;
        let (turn_status, turn_body) = post_json(&app, "/api/agent/chat/turns", payload.clone()).await;
        assert_eq!(
            turn_status, sync_status,
            "status must mirror sync for {payload}"
        );
        assert_eq!(
            turn_body, sync_body,
            "body must mirror sync for {payload}"
        );
        assert_eq!(turn_status, StatusCode::BAD_REQUEST);
        assert_eq!(turn_body["error"]["code"], "invalid_request");
    }

    // Unsupported content type: same 415 and body as the sync endpoint.
    let req = Request::builder()
        .method("POST")
        .uri("/api/agent/chat/turns")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("Hola"))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"]["code"], "unsupported_media_type");
}

/// Unknown (or expired) turn ids answer 404 {"error":"turn_not_found"}.
#[tokio::test]
async fn test_turns_unknown_turn_id_returns_404_turn_not_found() {
    let (app, _state, _tmp) = setup_test_app();

    let (status, body) = get_turn(&app, "no-such-turn-id").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body, json!({ "error": "turn_not_found" }));
}

/// While a turn runs, GET reports the current stage; the youtube/saving stages
/// are recorded around download_youtube_track / add_track_from_staged.
#[tokio::test]
async fn test_turns_records_youtube_and_saving_stages_in_order() {
    let (_app, state, _tmp) = setup_test_app();
    let state = state.with_youtube_downloader(Arc::new(FakeYouTubeDownloader));
    let pres = state.create_presentation.execute("Show Turnos").unwrap();

    let provider = Arc::new(MultiStepMockProvider::new(vec![
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "call_t_download".to_string(),
                name: "download_youtube_track".to_string(),
                arguments: json!({ "url": "https://youtu.be/dQw4w9WgXcQ" }).to_string(),
            }],
        },
        CompletionResponse {
            content: None,
            tool_calls: vec![ToolCall {
                id: "call_t_add".to_string(),
                name: "add_track_from_staged".to_string(),
                arguments: json!({
                    "presentation_id": pres.id,
                    "title": "Video de la usuaria"
                })
                .to_string(),
            }],
        },
        CompletionResponse {
            content: Some("Listo.".to_string()),
            tool_calls: vec![],
        },
    ]));
    let state = state.with_agent_provider(
        Some(provider),
        AgentLimits::default(),
        "openai/gpt-oss-120b".to_string(),
    );
    let app = create_router(state.clone());

    let (status, body) = post_json(
        &app,
        "/api/agent/chat/turns",
        json!({
            "message": "Descarga https://youtu.be/dQw4w9WgXcQ y guárdalo en Show Turnos",
            "presentation_id": pres.id,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let turn_id = body["turn_id"].as_str().unwrap().to_string();

    let turn = poll_until_finished(&app, &turn_id).await;
    assert_eq!(turn["status"], "done");

    let stages = turn["stages"].as_array().unwrap();
    let stage_ids: Vec<&str> = stages.iter().map(|s| s["stage"].as_str().unwrap()).collect();
    assert_eq!(stage_ids.first(), Some(&"thinking"), "first stage: {stage_ids:?}");
    assert!(
        stage_ids.contains(&"youtube"),
        "youtube stage must be recorded around download_youtube_track: {stage_ids:?}"
    );
    assert!(
        stage_ids.contains(&"saving"),
        "saving stage must be recorded around add_track_from_staged: {stage_ids:?}"
    );
    assert!(
        stage_ids.iter().position(|s| *s == "youtube").unwrap()
            < stage_ids.iter().position(|s| *s == "saving").unwrap(),
        "youtube must come before saving: {stage_ids:?}"
    );
    let labels: Vec<&str> = stages.iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert!(labels.contains(&"Descargando de YouTube"));
    assert!(labels.contains(&"Guardando en el repertorio"));
    for s in stages {
        assert!(s["at_ms"].as_u64().is_some(), "at_ms must be an int: {s}");
    }
    // Last reported stage is exposed as stage/stage_label.
    assert_eq!(turn["stage"], "saving");
    assert_eq!(turn["stage_label"], "Guardando en el repertorio");

    // The turn really did the work: the track landed in the presentation.
    let actions = turn["response"]["actions_taken"].as_array().unwrap();
    assert_eq!(
        actions
            .iter()
            .map(|a| a["tool"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["download_youtube_track", "add_track_from_staged"]
    );
    assert_eq!(
        state.item_repo.list_by_presentation(&pres.id).unwrap().len(),
        1
    );
}

/// The async endpoint accepts the same multipart bodies as the sync endpoint.
#[tokio::test]
async fn test_turns_accepts_multipart_like_sync_endpoint() {
    let (_app, state, _tmp) = setup_test_app();
    let pres = state.create_presentation.execute("Show Multipart Turnos").unwrap();

    let provider = Arc::new(MultiStepMockProvider::new(vec![CompletionResponse {
        content: None,
        tool_calls: vec![ToolCall {
            id: "call_m_add".to_string(),
            name: "add_track_from_staged".to_string(),
            arguments: json!({
                "presentation_id": pres.id,
                "title": "Pista adjunta"
            })
            .to_string(),
        }],
    }]));
    let state = state.with_agent_provider(
        Some(provider),
        AgentLimits::default(),
        "openai/gpt-oss-120b".to_string(),
    );
    let app = create_router(state.clone());

    let boundary = "----WebKitFormBoundaryTurns";
    let audio_bytes = [0xFF, 0xFB, 0x90, 0x64, 0x00, 0x00, 0x00, 0x00];
    let body_bytes = build_multipart(
        boundary,
        &[("presentation_id", &pres.id), ("message", "Añade esta pista")],
        &[("file", "bateria.mp3", "audio/mpeg", &audio_bytes)],
    );

    let req = Request::builder()
        .method("POST")
        .uri("/api/agent/chat/turns")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={}", boundary),
        )
        .body(Body::from(body_bytes))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "running");
    let turn_id = json["turn_id"].as_str().unwrap().to_string();

    let turn = poll_until_finished(&app, &turn_id).await;
    assert_eq!(turn["status"], "done");
    let actions = turn["response"]["actions_taken"].as_array().unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0]["tool"], "add_track_from_staged");
    assert_eq!(
        state.item_repo.list_by_presentation(&pres.id).unwrap().len(),
        1
    );
    // The multipart path reports "saving" around the add as well.
    let stage_ids: Vec<&str> = turn["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["stage"].as_str().unwrap())
        .collect();
    assert!(stage_ids.contains(&"saving"), "stages: {stage_ids:?}");
}

/// The synchronous endpoint keeps working exactly as before (200, streamed body).
#[tokio::test]
async fn test_sync_chat_endpoint_still_answers_200() {
    let (app, _state, _tmp) = setup_app_with_provider(CompletionResponse {
        content: Some("¡Hola! Soy Ressy.".to_string()),
        tool_calls: vec![],
    });

    let (status, body) = post_json(&app, "/api/agent/chat", json!({ "message": "Hola" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["message"], "¡Hola! Soy Ressy.");
    assert_eq!(body["actions_taken"], json!([]));
}
