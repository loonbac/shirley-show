//! Active chat model for the in-panel model switch (S1/T1 of
//! `odd/tasks/panel-chat-model.md`).
//!
//! The registry owns the model id the agent sends in every
//! [`crate::ports::chat_completion_provider::CompletionRequest`]. It is loaded
//! at startup from a validated JSON file under the writable data directory
//! (`agent-model.json`); when the file is absent or invalid the configured env
//! model is used instead. A successful switch is persisted atomically (temp
//! file + rename) so it survives restarts, and invalid input never changes the
//! active model or the file.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// Curated model ids reported by `GET /api/agent/model`.
pub const AGENT_MODEL_SUGGESTIONS: [&str; 3] = [
    "hy4-flash-free",
    "deepseek-v4.1-flash",
    "openai/gpt-oss-120b",
];

/// Maximum length of a model id, in characters.
pub const MAX_MODEL_LEN: usize = 128;

const MODEL_FILE_NAME: &str = "agent-model.json";

/// Validates a raw model id: trimmed, 1..=128 chars, and only ASCII
/// letters/digits plus `-_. / :` (the characters real provider ids use).
/// Returns the trimmed id, or `None` when invalid.
pub fn validate_model(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_MODEL_LEN {
        return None;
    }
    let charset_ok = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':'));
    charset_ok.then(|| trimmed.to_string())
}

/// Why a [`AgentModelRegistry::set_model`] call was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetModelError {
    /// The value failed validation; nothing was changed.
    InvalidModel,
    /// The validated model could not be persisted; the in-memory model was
    /// left unchanged as well.
    Persist(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedModel {
    model: String,
}

struct RegistryInner {
    active: String,
    /// Whether `active` came from a valid persisted file. When false, the
    /// configured env model may still be adopted at startup (see
    /// [`AgentModelRegistry::adopt_configured_model`]).
    loaded_from_file: bool,
}

/// Owns the active chat model and its persisted file.
pub struct AgentModelRegistry {
    file_path: PathBuf,
    inner: RwLock<RegistryInner>,
}

impl AgentModelRegistry {
    /// Loads the persisted model from `data_dir/agent-model.json`; when the
    /// file is absent or invalid, `fallback_model` (the configured env model)
    /// becomes the active model.
    pub fn new(data_dir: &Path, fallback_model: impl Into<String>) -> Self {
        let file_path = data_dir.join(MODEL_FILE_NAME);
        let (active, loaded_from_file) = match Self::load_file(&file_path) {
            Some(model) => (model, true),
            None => (fallback_model.into(), false),
        };
        Self {
            file_path,
            inner: RwLock::new(RegistryInner {
                active,
                loaded_from_file,
            }),
        }
    }

    /// Reads and validates the persisted file. Any read/parse/validation
    /// failure means "no persisted model".
    fn load_file(path: &Path) -> Option<String> {
        let raw = fs::read_to_string(path).ok()?;
        let parsed: PersistedModel = serde_json::from_str(&raw).ok()?;
        validate_model(&parsed.model)
    }

    /// Path of the persistence file (`<data_dir>/agent-model.json`).
    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// The model id the next agent turn will use.
    pub fn active_model(&self) -> String {
        self.inner.read().unwrap().active.clone()
    }

    /// Curated suggestions plus the active model when it is not listed.
    pub fn suggestions(&self) -> Vec<String> {
        let active = self.active_model();
        let mut suggestions: Vec<String> = AGENT_MODEL_SUGGESTIONS
            .iter()
            .map(|s| s.to_string())
            .collect();
        if !suggestions.iter().any(|s| s == &active) {
            suggestions.push(active);
        }
        suggestions
    }

    /// Validates, persists and activates a new model. Invalid input returns
    /// [`SetModelError::InvalidModel`] and changes neither memory nor file; a
    /// persistence failure returns [`SetModelError::Persist`] and also leaves
    /// the active model unchanged.
    pub fn set_model(&self, raw: &str) -> Result<String, SetModelError> {
        let model = validate_model(raw).ok_or(SetModelError::InvalidModel)?;
        self.persist(&model)?;
        let mut inner = self.inner.write().unwrap();
        inner.active = model.clone();
        inner.loaded_from_file = true;
        Ok(model)
    }

    /// Adopts the configured env model when no valid persisted file was loaded.
    /// Called when the agent provider is (re)built with its configured model:
    /// a valid persisted switch always wins over the env configuration.
    pub fn adopt_configured_model(&self, model: &str) {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut inner = self.inner.write().unwrap();
        if !inner.loaded_from_file {
            inner.active = trimmed.to_string();
        }
    }

    /// Atomic write: temp file in the same directory, then rename over the
    /// target, so a crash never leaves a half-written model file.
    fn persist(&self, model: &str) -> Result<(), SetModelError> {
        let payload = PersistedModel {
            model: model.to_string(),
        };
        let json =
            serde_json::to_string(&payload).map_err(|e| SetModelError::Persist(e.to_string()))?;
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent).map_err(|e| SetModelError::Persist(e.to_string()))?;
        }
        let tmp_path = self.file_path.with_extension("json.tmp");
        fs::write(&tmp_path, json).map_err(|e| SetModelError::Persist(e.to_string()))?;
        fs::rename(&tmp_path, &self.file_path).map_err(|e| {
            // Best-effort cleanup of the temp file; the target was not touched.
            let _ = fs::remove_file(&tmp_path);
            SetModelError::Persist(e.to_string())
        })?;
        Ok(())
    }
}
