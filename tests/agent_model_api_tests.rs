//! Focused tests for the in-panel chat model switch (S1/T1 of
//! `odd/tasks/panel-chat-model.md`).
//!
//! Contract under test:
//! - `GET /api/agent/model` -> 200 `{"model": string, "suggestions": string[]}`
//! - `PATCH /api/agent/model` `{"model": string}` -> 200 same shape on success
//! - invalid/empty/malformed model -> 400 `{"error":"invalid_model"}`, no state change
//! - validation: trim, 1..=128 chars, ASCII letters/digits and `-_. / :` only
//! - suggestions: the curated list plus the active model when not listed
//! - persistence: validated atomic JSON file under `config.data_dir`, loaded at
//!   startup; absent/invalid file falls back to the configured env model
//! - a changed model reaches the next `CompletionRequest` without restart

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

use shirley_show::config::{Config, GroqConfig};
use shirley_show::domain::agent_message::CompletionResponse;
use shirley_show::infra::filesystem::LocalAudioStorage;
use shirley_show::infra::groq::error::ProviderError;
use shirley_show::infra::sqlite::{init_pool, migrate_pool};
use shirley_show::ports::chat_completion_provider::{ChatCompletionProvider, CompletionRequest};
use shirley_show::router::create_router;
use shirley_show::state::AppState;
use shirley_show::state::app_state::agent_model_registry::{
    AGENT_MODEL_SUGGESTIONS, AgentModelRegistry, SetModelError, validate_model,
};
use shirley_show::use_cases::agent_chat::AgentLimits;

const ENV_MODEL: &str = "env-configured-model";

// ---------------------------------------------------------------------------
// Validation rules
// ---------------------------------------------------------------------------

#[test]
fn test_validate_model_accepts_trimmed_provider_ids() {
    for suggestion in AGENT_MODEL_SUGGESTIONS {
        assert_eq!(
            validate_model(suggestion).as_deref(),
            Some(suggestion),
            "curated suggestion must validate: {suggestion}"
        );
    }
    // Surrounding whitespace is trimmed before validating.
    assert_eq!(
        validate_model("  openai/gpt-oss-120b\n").as_deref(),
        Some("openai/gpt-oss-120b")
    );
    // Every allowed punctuation class.
    assert_eq!(
        validate_model("Org/Model:v1.2_beta-x").as_deref(),
        Some("Org/Model:v1.2_beta-x")
    );
    // Exactly 128 chars is accepted.
    let max = "a".repeat(128);
    assert_eq!(validate_model(&max).as_deref(), Some(max.as_str()));
}

#[test]
fn test_validate_model_rejects_empty_too_long_and_bad_chars() {
    assert_eq!(validate_model(""), None);
    assert_eq!(validate_model("   \t\n "), None);
    // 129 chars rejected.
    assert_eq!(validate_model(&"a".repeat(129)), None);
    // Interior space is not allowed even after trimming the ends.
    assert_eq!(validate_model("bad model"), None);
    for bad in [
        "model;rm -rf",
        "mo\ndel", // interior control char is not trimmed away
        "modelo-ñ",
        "mod€l",
        "a b",
        "m(x)",
        "\"quoted\"",
    ] {
        assert_eq!(validate_model(bad), None, "must reject: {bad:?}");
    }
}

// ---------------------------------------------------------------------------
// Registry: persistence, atomicity, startup load, invalid input isolation
// ---------------------------------------------------------------------------

fn model_file(data_dir: &Path) -> PathBuf {
    data_dir.join("agent-model.json")
}

#[test]
fn test_registry_persists_atomically_and_reloads_on_startup() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();

    let registry = AgentModelRegistry::new(&data_dir, ENV_MODEL);
    assert_eq!(registry.active_model(), ENV_MODEL);
    assert!(!model_file(&data_dir).exists(), "no file before any switch");

    let active = registry.set_model("  hy4-flash-free ").unwrap();
    assert_eq!(active, "hy4-flash-free");
    assert_eq!(registry.active_model(), "hy4-flash-free");

    // The persisted file is validated JSON with exactly the active model, and
    // the atomic write left no temporary file behind.
    let raw = std::fs::read_to_string(model_file(&data_dir)).unwrap();
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["model"], "hy4-flash-free");
    let entries: Vec<_> = std::fs::read_dir(&data_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        entries,
        vec!["agent-model.json".to_string()],
        "atomic write must leave only the final file: {entries:?}"
    );

    // A fresh registry over the same data dir (a restart) loads the file.
    let reloaded = AgentModelRegistry::new(&data_dir, ENV_MODEL);
    assert_eq!(reloaded.active_model(), "hy4-flash-free");
}

#[test]
fn test_registry_falls_back_to_env_model_when_file_absent_or_invalid() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();

    // Absent file -> fallback.
    assert_eq!(
        AgentModelRegistry::new(&data_dir, ENV_MODEL).active_model(),
        ENV_MODEL
    );

    // Garbage content -> fallback.
    std::fs::write(model_file(&data_dir), "not json at all").unwrap();
    assert_eq!(
        AgentModelRegistry::new(&data_dir, ENV_MODEL).active_model(),
        ENV_MODEL
    );

    // Valid JSON but invalid model value -> fallback.
    std::fs::write(model_file(&data_dir), json!({"model": "bad model!"}).to_string()).unwrap();
    assert_eq!(
        AgentModelRegistry::new(&data_dir, ENV_MODEL).active_model(),
        ENV_MODEL
    );

    // Valid JSON but wrong shape -> fallback.
    std::fs::write(model_file(&data_dir), json!({"other": 1}).to_string()).unwrap();
    assert_eq!(
        AgentModelRegistry::new(&data_dir, ENV_MODEL).active_model(),
        ENV_MODEL
    );
}

#[test]
fn test_registry_invalid_set_leaves_state_and_file_unchanged() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();

    // Fresh registry: an invalid set must not create the file nor change state.
    let registry = AgentModelRegistry::new(&data_dir, ENV_MODEL);
    for bad in ["", "   ", "bad model", "a".repeat(129).as_str(), "modelo-ñ"] {
        assert!(matches!(
            registry.set_model(bad),
            Err(SetModelError::InvalidModel)
        ));
        assert_eq!(registry.active_model(), ENV_MODEL);
        assert!(!model_file(&data_dir).exists());
    }

    // After a valid switch, invalid input changes neither memory nor file.
    registry.set_model("hy4-flash-free").unwrap();
    let before = std::fs::read_to_string(model_file(&data_dir)).unwrap();
    for bad in ["", "nope nope", "x".repeat(200).as_str()] {
        assert!(matches!(
            registry.set_model(bad),
            Err(SetModelError::InvalidModel)
        ));
    }
    assert_eq!(registry.active_model(), "hy4-flash-free");
    assert_eq!(std::fs::read_to_string(model_file(&data_dir)).unwrap(), before);
}

#[test]
fn test_registry_suggestions_include_active_model_once() {
    let tmp = TempDir::new().unwrap();
    let registry = AgentModelRegistry::new(tmp.path(), ENV_MODEL);

    let suggestions = registry.suggestions();
    for s in AGENT_MODEL_SUGGESTIONS {
        assert!(suggestions.iter().any(|x| x == s), "missing curated {s}");
    }
    // Active model not in the curated list is appended.
    assert!(suggestions.iter().any(|x| x == ENV_MODEL));

    // Active model already curated: listed exactly once, no duplicate.
    registry.set_model("deepseek-v4.1-flash").unwrap();
    let suggestions = registry.suggestions();
    assert_eq!(
        suggestions
            .iter()
            .filter(|x| x.as_str() == "deepseek-v4.1-flash")
            .count(),
        1
    );
}

// ---------------------------------------------------------------------------
// HTTP endpoints
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct RecordingProvider {
    recorded: Arc<std::sync::Mutex<Vec<CompletionRequest>>>,
}

impl ChatCompletionProvider for RecordingProvider {
    fn complete(
        &self,
        request: CompletionRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<CompletionResponse, ProviderError>> + Send,
        >,
    > {
        self.recorded.lock().unwrap().push(request);
        Box::pin(async move {
            Ok(CompletionResponse {
                content: Some("ok".to_string()),
                tool_calls: vec![],
            })
        })
    }
}

impl RecordingProvider {
    fn recorded_models(&self) -> Vec<String> {
        self.recorded
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.model.clone())
            .collect()
    }
}

fn test_config(data_dir: &Path) -> Config {
    Config {
        bind_addr: "127.0.0.1:3000".parse().unwrap(),
        data_dir: data_dir.to_path_buf(),
        frontend_dir: data_dir.join("frontend"),
        groq: GroqConfig {
            model: ENV_MODEL.to_string(),
            ..Default::default()
        },
        yt_dlp_bin: None,
        agent_timeout_secs: 120,
        separation_timeout_secs: 600,
        remote_separation_timeout_secs: 1500,
        yt_cookies_path: data_dir.join("yt-cookies.txt"),
        yt_proxy: None,
        surface: shirley_show::config::SurfaceConfig::new(None, None),
    }
}

fn build_state_in(tmp: &TempDir, data_dir: &Path) -> AppState {
    std::fs::create_dir_all(data_dir).unwrap();
    std::fs::create_dir_all(data_dir.join("frontend")).unwrap();
    let audio_dir = tmp.path().join("audio");
    std::fs::create_dir_all(audio_dir.join("files")).unwrap();
    std::fs::create_dir_all(audio_dir.join("staging")).unwrap();

    let db_path = tmp.path().join("test.sqlite3");
    let pool = init_pool(db_path.to_str().unwrap()).unwrap();
    migrate_pool(&pool).unwrap();

    let storage = Arc::new(LocalAudioStorage::new(audio_dir));
    let staged_audio_registry =
        Arc::new(shirley_show::state::staged_audio_registry::StagedAudioRegistry::new());
    let youtube_downloader = Arc::new(shirley_show::infra::youtube::ProcessYoutubeDownloader::new(
        shirley_show::infra::youtube::ProcessYoutubeDownloaderConfig::default(),
    ));

    let config = test_config(data_dir);
    AppState::new_with_all_components_and_config(
        pool,
        storage,
        staged_audio_registry,
        youtube_downloader,
        &config,
    )
}

/// Builds a state whose data dir is a fresh temp dir; the TempDir is returned
/// so the caller keeps it alive.
fn build_state(data_dir: &Path) -> (AppState, TempDir) {
    let tmp = TempDir::new().unwrap();
    let state = build_state_in(&tmp, data_dir);
    (state, tmp)
}

/// Builds an app whose agent provider records every CompletionRequest.
fn setup_recording_app() -> (axum::Router, AppState, Arc<RecordingProvider>, TempDir) {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let state = build_state_in(&tmp, &data_dir);
    let provider = Arc::new(RecordingProvider::default());
    let state = state.with_agent_provider(
        Some(provider.clone()),
        AgentLimits::default(),
        ENV_MODEL.to_string(),
    );
    let app = create_router(state.clone());
    (app, state, provider, tmp)
}

async fn get_model_json(app: &axum::Router) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("GET")
        .uri("/api/agent/model")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

async fn patch_model(app: &axum::Router, body: String) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("PATCH")
        .uri("/api/agent/model")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

async fn post_chat(app: &axum::Router, message: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/api/agent/chat")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "message": message }).to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

#[tokio::test]
async fn test_get_model_returns_active_model_and_curated_suggestions() {
    let (app, _state, _provider, _tmp) = setup_recording_app();

    let (status, body) = get_model_json(&app).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["model"], ENV_MODEL);
    let suggestions = body["suggestions"].as_array().unwrap();
    for s in AGENT_MODEL_SUGGESTIONS {
        assert!(
            suggestions.iter().any(|x| x.as_str() == Some(s)),
            "suggestions must include {s}: {body}"
        );
    }
    // Active model is not in the curated list here, so it is appended.
    assert!(suggestions.iter().any(|x| x.as_str() == Some(ENV_MODEL)));
    // Exact top-level shape: only `model` and `suggestions`.
    let obj = body.as_object().unwrap();
    assert_eq!(obj.len(), 2, "unexpected extra keys: {body}");
}

#[tokio::test]
async fn test_patch_model_switches_persists_and_get_reflects_it() {
    let (app, state, _provider, _tmp) = setup_recording_app();

    let (status, body) = patch_model(&app, json!({ "model": "hy4-flash-free" }).to_string()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["model"], "hy4-flash-free");
    let suggestions = body["suggestions"].as_array().unwrap();
    for s in AGENT_MODEL_SUGGESTIONS {
        assert!(suggestions.iter().any(|x| x.as_str() == Some(s)));
    }

    // GET reflects the switch without restart.
    let (status, body) = get_model_json(&app).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["model"], "hy4-flash-free");

    // The switch was persisted under the app's data dir.
    let persisted = std::fs::read_to_string(state.agent_model_registry.file_path())
        .expect("persisted model file must exist after PATCH");
    let parsed: Value = serde_json::from_str(&persisted).unwrap();
    assert_eq!(parsed["model"], "hy4-flash-free");
}

#[tokio::test]
async fn test_patch_model_appends_active_model_to_suggestions_once() {
    let (app, _state, _provider, _tmp) = setup_recording_app();

    // Active model outside the curated list appears in suggestions.
    let (_, body) = patch_model(&app, json!({ "model": "custom/model:9" }).to_string()).await;
    let suggestions = body["suggestions"].as_array().unwrap();
    assert!(suggestions.iter().any(|x| x.as_str() == Some("custom/model:9")));

    // Active model already curated: no duplicate.
    let (_, body) = patch_model(&app, json!({ "model": "deepseek-v4.1-flash" }).to_string()).await;
    let suggestions = body["suggestions"].as_array().unwrap();
    assert_eq!(
        suggestions
            .iter()
            .filter(|x| x.as_str() == Some("deepseek-v4.1-flash"))
            .count(),
        1
    );
}

#[tokio::test]
async fn test_patch_model_invalid_bodies_return_400_invalid_model_and_change_nothing() {
    let (app, state, _provider, _tmp) = setup_recording_app();

    let invalid_bodies = [
        // empty / whitespace-only model
        json!({ "model": "" }).to_string(),
        json!({ "model": "   " }).to_string(),
        // over 128 chars
        json!({ "model": "a".repeat(129) }).to_string(),
        // forbidden characters
        json!({ "model": "bad model" }).to_string(),
        json!({ "model": "modelo-ñ" }).to_string(),
        json!({ "model": "a;b" }).to_string(),
        // malformed payloads: missing field, wrong type, broken JSON
        json!({}).to_string(),
        json!({ "model": 42 }).to_string(),
        json!({ "model": null }).to_string(),
        "{not json".to_string(),
        "[]".to_string(),
    ];

    for body in invalid_bodies {
        let (status, resp) = patch_model(&app, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body must be rejected 400");
        assert_eq!(
            resp,
            json!({ "error": "invalid_model" }),
            "error body must be exactly {{error: invalid_model}}: {resp}"
        );
        // No state change: GET still reports the configured model.
        let (status, get_body) = get_model_json(&app).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(get_body["model"], ENV_MODEL);
    }

    // No persisted file was created by any rejected PATCH.
    assert!(
        !state.agent_model_registry.file_path().exists(),
        "rejected PATCH must not write the persistence file"
    );
}

#[tokio::test]
async fn test_changed_model_reaches_next_completion_request_without_restart() {
    let (app, _state, provider, _tmp) = setup_recording_app();

    // Before any switch, the chat turn uses the configured model.
    let (status, _) = post_chat(&app, "Hola").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(provider.recorded_models(), vec![ENV_MODEL.to_string()]);

    // Switch the model through the API.
    let (status, body) = patch_model(&app, json!({ "model": "hy4-flash-free" }).to_string()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["model"], "hy4-flash-free");

    // The very next sync chat turn already uses the new model.
    let (status, _) = post_chat(&app, "Hola de nuevo").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        provider.recorded_models(),
        vec![ENV_MODEL.to_string(), "hy4-flash-free".to_string()]
    );

    // And so does the next async turn (POST /api/agent/chat/turns).
    let req = Request::builder()
        .method("POST")
        .uri("/api/agent/chat/turns")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "message": "turn async" }).to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let started: Value = serde_json::from_slice(&bytes).unwrap();
    let turn_id = started["turn_id"].as_str().unwrap().to_string();

    // Poll the turn until it finishes (bounded).
    let mut finished = Value::Null;
    for _ in 0..100 {
        let req = Request::builder()
            .method("GET")
            .uri(format!("/api/agent/chat/turns/{turn_id}"))
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let snapshot: Value = serde_json::from_slice(&bytes).unwrap();
        if snapshot["status"] != "running" {
            finished = snapshot;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(finished["status"], "done", "turn must finish: {finished}");

    assert_eq!(
        provider.recorded_models(),
        vec![
            ENV_MODEL.to_string(),
            "hy4-flash-free".to_string(),
            "hy4-flash-free".to_string()
        ],
        "the async turn after the PATCH must use the new model"
    );
}

#[tokio::test]
async fn test_persisted_model_survives_a_restart_and_wins_over_env_model() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");

    // First "process": switch the model through the API.
    {
        let (state, _guard) = build_state(&data_dir);
        let provider = Arc::new(RecordingProvider::default());
        let state = state.with_agent_provider(
            Some(provider),
            AgentLimits::default(),
            ENV_MODEL.to_string(),
        );
        let app = create_router(state);
        let (status, body) = patch_model(&app, json!({ "model": "openai/gpt-oss-120b" }).to_string()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["model"], "openai/gpt-oss-120b");
        assert!(data_dir.join("agent-model.json").exists());
    }

    // Second "process" over the same data dir: the persisted file wins.
    {
        let (state, _guard) = build_state(&data_dir);
        let provider = Arc::new(RecordingProvider::default());
        let state = state.with_agent_provider(
            Some(provider.clone()),
            AgentLimits::default(),
            ENV_MODEL.to_string(),
        );
        let app = create_router(state);

        let (status, body) = get_model_json(&app).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["model"], "openai/gpt-oss-120b");

        // The next turn after the restart also uses the persisted model.
        let (status, _) = post_chat(&app, "Hola tras reinicio").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            provider.recorded_models(),
            vec!["openai/gpt-oss-120b".to_string()]
        );
    }
}

#[tokio::test]
async fn test_invalid_persisted_file_at_startup_falls_back_to_env_model() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(
        data_dir.join("agent-model.json"),
        json!({ "model": "not a valid model!" }).to_string(),
    )
    .unwrap();

    let (state, _guard) = build_state(&data_dir);
    let provider = Arc::new(RecordingProvider::default());
    let state = state.with_agent_provider(
        Some(provider.clone()),
        AgentLimits::default(),
        ENV_MODEL.to_string(),
    );
    let app = create_router(state);

    let (status, body) = get_model_json(&app).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["model"], ENV_MODEL, "invalid file must fall back to env model");

    let (status, _) = post_chat(&app, "Hola").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(provider.recorded_models(), vec![ENV_MODEL.to_string()]);
}
