//! Async agent turns (shared contract B of `odd/tasks/global-agent-chat.md`, S6).
//!
//! `POST /api/agent/chat/turns` accepts the same body as the synchronous
//! `POST /api/agent/chat`, answers `202` right away and keeps running the very
//! same use case in a spawned task, so a separation requested through the
//! public site (behind Cloudflare, 100 s response limit) no longer fails just
//! because it is slow. `GET /api/agent/chat/turns/{turn_id}` reports the status,
//! the elapsed time, the progress stages seen so far and, once finished, the
//! exact body the synchronous endpoint would have returned (or the exact error
//! status/body a synchronous call would have produced).
//!
//! The registry is in-memory, bounded, and keeps finished turns for
//! [`FINISHED_TURN_RETENTION`] so a client can poll a result after it completes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::infra::vocal::progress::{self, SeparationProgress};
use crate::use_cases::agent_chat::{AgentChat, AgentChatInput, AgentChatOutput};

/// How long a finished turn stays pollable.
pub const FINISHED_TURN_RETENTION: Duration = Duration::from_secs(30 * 60);
/// Hard bound on stored turns; oldest finished turns are evicted first.
pub const MAX_STORED_TURNS: usize = 128;

/// One recorded progress stage, relative to the start of the turn.
#[derive(Debug, Clone, Serialize)]
pub struct TurnStageRecord {
    pub stage: String,
    pub label: String,
    pub at_ms: u64,
}

/// The [`SeparationProgress`] sink of a single turn: appends every reported
/// stage with its offset in milliseconds from the turn start.
pub struct TurnProgressRecorder {
    start: Instant,
    stages: Mutex<Vec<TurnStageRecord>>,
}

impl TurnProgressRecorder {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            stages: Mutex::new(Vec::new()),
        }
    }

    pub fn stages(&self) -> Vec<TurnStageRecord> {
        self.stages.lock().unwrap().clone()
    }

    pub fn last(&self) -> Option<TurnStageRecord> {
        self.stages.lock().unwrap().last().cloned()
    }
}

impl Default for TurnProgressRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl SeparationProgress for TurnProgressRecorder {
    fn stage(&self, stage: &str, label: &str) {
        let record = TurnStageRecord {
            stage: stage.to_string(),
            label: label.to_string(),
            at_ms: self.start.elapsed().as_millis() as u64,
        };
        self.stages.lock().unwrap().push(record);
    }
}

enum TurnOutcome {
    Running,
    Done { response: AgentChatOutput },
    Error { status: u16, body: Value },
}

/// A single async turn: its progress recorder is shared with the registry entry
/// so `GET` can read the stages while the turn is still running.
pub struct AgentTurn {
    pub id: String,
    started_at: Instant,
    pub recorder: Arc<TurnProgressRecorder>,
    outcome: Mutex<TurnOutcome>,
    finished_at: Mutex<Option<Instant>>,
}

impl AgentTurn {
    fn new(id: String) -> Arc<Self> {
        Arc::new(Self {
            id,
            started_at: Instant::now(),
            recorder: Arc::new(TurnProgressRecorder::new()),
            outcome: Mutex::new(TurnOutcome::Running),
            finished_at: Mutex::new(None),
        })
    }

    fn started_at(&self) -> Instant {
        self.started_at
    }

    fn is_finished(&self) -> bool {
        !matches!(&*self.outcome.lock().unwrap(), TurnOutcome::Running)
    }

    /// Expired = finished longer ago than [`FINISHED_TURN_RETENTION`].
    fn is_expired(&self) -> bool {
        let finished_at = match *self.finished_at.lock().unwrap() {
            Some(at) => at,
            None => return false,
        };
        finished_at.elapsed() > FINISHED_TURN_RETENTION
    }

    fn finish(&self, outcome: TurnOutcome) {
        *self.outcome.lock().unwrap() = outcome;
        *self.finished_at.lock().unwrap() = Some(Instant::now());
    }

    pub fn elapsed_ms(&self) -> u64 {
        let end = self
            .finished_at
            .lock()
            .unwrap()
            .unwrap_or_else(Instant::now);
        end.saturating_duration_since(self.started_at).as_millis() as u64
    }

    /// The exact JSON body of `GET /api/agent/chat/turns/{turn_id}`.
    pub fn snapshot(&self) -> Value {
        let (status, response, error) = match &*self.outcome.lock().unwrap() {
            TurnOutcome::Running => ("running", Value::Null, Value::Null),
            TurnOutcome::Done { response } => (
                "done",
                serde_json::to_value(response).unwrap_or(Value::Null),
                Value::Null,
            ),
            TurnOutcome::Error { status, body } => (
                "error",
                Value::Null,
                json!({ "status": status, "body": body }),
            ),
        };
        let last = self.recorder.last();
        json!({
            "turn_id": self.id,
            "status": status,
            "elapsed_ms": self.elapsed_ms(),
            "stage": last.as_ref().map(|s| s.stage.clone()),
            "stage_label": last.as_ref().map(|s| s.label.clone()),
            "stages": self.recorder.stages(),
            "response": response,
            "error": error,
        })
    }
}

/// Bounded in-memory registry of async turns.
#[derive(Clone)]
pub struct AgentTurnRegistry {
    turns: Arc<Mutex<HashMap<String, Arc<AgentTurn>>>>,
    max: usize,
}

impl AgentTurnRegistry {
    pub fn new() -> Self {
        Self {
            turns: Arc::new(Mutex::new(HashMap::new())),
            max: MAX_STORED_TURNS,
        }
    }

    /// Creates and registers a new running turn, evicting expired/oldest turns
    /// when the bound would be exceeded.
    pub fn create(&self) -> Arc<AgentTurn> {
        let turn = AgentTurn::new(uuid::Uuid::new_v4().to_string());
        let mut turns = self.turns.lock().unwrap();
        turns.retain(|_, t| !t.is_expired());
        while turns.len() >= self.max {
            let victim = turns
                .iter()
                .filter(|(_, t)| t.is_finished())
                .min_by_key(|(_, t)| t.started_at())
                .map(|(k, _)| k.clone())
                .or_else(|| {
                    turns
                        .iter()
                        .min_by_key(|(_, t)| t.started_at())
                        .map(|(k, _)| k.clone())
                });
            match victim {
                Some(key) => {
                    turns.remove(&key);
                }
                None => break,
            }
        }
        turns.insert(turn.id.clone(), turn.clone());
        turn
    }

    /// Looks a turn up; unknown or expired turns are `None` (the handler answers
    /// `404 {"error":"turn_not_found"}`).
    pub fn get(&self, turn_id: &str) -> Option<Arc<AgentTurn>> {
        let turns = self.turns.lock().unwrap();
        let turn = turns.get(turn_id)?;
        if turn.is_expired() {
            return None;
        }
        Some(turn.clone())
    }
}

impl Default for AgentTurnRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Runs the same use case as the synchronous handler inside a spawned task,
/// wrapped in a [`progress::SEPARATION_PROGRESS`] scope whose recorder appends
/// the stages to the registry entry. `thinking` is reported at the start; the
/// dispatcher reports `youtube` around `download_youtube_track` and `saving`
/// around `add_track_from_staged`; the separator adapters report their own stages.
pub fn run_turn(
    agent_chat: Arc<AgentChat>,
    turn: Arc<AgentTurn>,
    input: AgentChatInput,
    session_id: String,
    pool: crate::infra::sqlite::connect::DbPool,
) {
    let start_time = tokio::time::Instant::now();
    let conversation_id = input
        .conversation_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let user_text = input.message.clone();
    let user_presentation_id = input.presentation_id.clone();
    tokio::spawn(async move {
        // Persist the user message before executing, and the assistant reply
        // plus the turn outcome when it finishes (see chat_history docs).
        if let Err(e) = crate::infra::sqlite::chat_history::append_message(
            &pool,
            &conversation_id,
            user_presentation_id.as_deref(),
            "user",
            &user_text,
            None,
        ) {
            eprintln!("chat history user append failed: {e}");
        }
        let recorder: Arc<dyn SeparationProgress> = turn.recorder.clone();
        let persisted_conversation_id = conversation_id.clone();
        let work = tokio::spawn(progress::SEPARATION_PROGRESS.scope(recorder, async move {
            progress::report(
                progress::stages::THINKING.0,
                progress::stages::THINKING.1,
            );
            let execution = crate::infra::groq::client::CURRENT_SESSION_ID.scope(
                session_id,
                agent_chat.execute_dynamic(input, start_time),
            );
            let mut output = execution.await;
            // Same as the synchronous handler: the answer always carries the
            // conversation id the client sent (or the one generated for it).
            output.conversation_id = conversation_id;
            output
        }));
        match work.await {
            Ok(output) => {
                if let Err(e) = crate::infra::sqlite::chat_history::append_message(
                    &pool,
                    &persisted_conversation_id,
                    user_presentation_id.as_deref(),
                    "assistant",
                    &output.message,
                    output.notice.as_ref().map(|n| n.code.as_str()),
                ) {
                    eprintln!("chat history assistant append failed: {e}");
                }
                if let Err(e) = crate::infra::sqlite::chat_history::record_turn(
                    &pool,
                    &turn.id,
                    &persisted_conversation_id,
                    "done",
                    None,
                    output.notice.as_ref().map(|n| n.code.as_str()),
                    Some(start_time.elapsed().as_millis() as i64),
                ) {
                    eprintln!("chat history turn record failed: {e}");
                }
                turn.finish(TurnOutcome::Done { response: output })
            }
            Err(_join_err) => {
                if let Err(e) = crate::infra::sqlite::chat_history::record_turn(
                    &pool,
                    &turn.id,
                    &persisted_conversation_id,
                    "error",
                    None,
                    Some("internal_error"),
                    Some(start_time.elapsed().as_millis() as i64),
                ) {
                    eprintln!("chat history turn record failed: {e}");
                }
                turn.finish(TurnOutcome::Error {
                status: 500,
                body: json!({
                    "error": {
                        "code": "internal_error",
                        "message": "Internal server error occurred"
                    }
                }),
                })
            }
        }
    });
}
