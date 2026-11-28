//! Progress reporting for vocal separation (S7 of `odd/tasks/global-agent-chat.md`).
//!
//! The chat backend scopes [`SEPARATION_PROGRESS`] around an async turn; the
//! separator adapters then report their stages through [`report`]. Outside a
//! scope `report` is a no-op, so every existing caller keeps working unchanged.
//!
//! Tokio propagates task-locals to tasks spawned inside the scope, so the
//! detached rental/pipeline tasks of the adapters report into the same sink.

use std::sync::Arc;

/// Stage ids and their user-facing labels, exactly as the shared contract
/// defines them. The chat backend itself reports `thinking`, `youtube` and
/// `saving`.
pub mod stages {
    pub const GPU_SEARCH: (&str, &str) = ("gpu_search", "Buscando GPU");
    pub const GPU_STARTING: (&str, &str) = ("gpu_starting", "Arrancando la máquina");
    /// Reported while a separation waits for the single GPU (job queue).
    pub const QUEUED: (&str, &str) = ("queued", "En cola, esperando la GPU");
    pub const UPLOADING: (&str, &str) = ("uploading", "Subiendo el audio");
    pub const SEPARATING: (&str, &str) = ("separating", "Separando las voces");
    pub const DOWNLOADING: (&str, &str) = ("downloading", "Descargando el resultado");
    pub const VERIFYING: (&str, &str) = ("verifying", "Verificando el audio");
    pub const THINKING: (&str, &str) = ("thinking", "Pensando");
    pub const YOUTUBE: (&str, &str) = ("youtube", "Descargando de YouTube");
    pub const SAVING: (&str, &str) = ("saving", "Guardando en el repertorio");
}

/// Sink for separation stage updates. Implemented by the chat backend; the
/// adapters only call [`report`].
pub trait SeparationProgress: Send + Sync {
    fn stage(&self, stage: &str, label: &str);
}

tokio::task_local! {
    pub static SEPARATION_PROGRESS: Arc<dyn SeparationProgress>;
}

/// Reports a stage to the scoped sink. No-op when the current task (or any
/// ancestor) has no [`SEPARATION_PROGRESS`] set.
pub fn report(stage: &str, label: &str) {
    let _ = SEPARATION_PROGRESS.try_with(|progress| progress.stage(stage, label));
}

/// Captures the sink of the current scope, if any. Tokio's task-locals do not
/// propagate into `tokio::spawn`ed tasks, so a detached task must re-enter the
/// captured value with [`run_in_scope`].
pub fn current() -> Option<Arc<dyn SeparationProgress>> {
    SEPARATION_PROGRESS.try_with(|progress| progress.clone()).ok()
}

/// Runs `future` inside the given scope value (or plainly when `None`), so
/// stages reported by a detached task reach the original sink.
pub async fn run_in_scope<F: Future>(scope: Option<Arc<dyn SeparationProgress>>, future: F) -> F::Output {
    match scope {
        Some(progress) => SEPARATION_PROGRESS.scope(progress, future).await,
        None => future.await,
    }
}
