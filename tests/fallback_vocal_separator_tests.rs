//! T2/T3: fallback composition and the honest "no GPU" message.

use std::future::Future;
use std::process::Command;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tokio::sync::Semaphore;

use shirley_show::domain::vocal_separation_mode::VocalSeparationMode;
use shirley_show::infra::vocal::fallback_vocal_separator::FallbackVocalSeparator;
use shirley_show::ports::vocal_separator::{
    SeparatedAudio, VocalSeparationError, VocalSeparationRequest, VocalSeparator,
};

#[derive(Clone)]
struct RecordingSeparator {
    name: &'static str,
    warm: bool,
    fail: bool,
    /// Fails only after the assignment window elapsed, i.e. after Google gave
    /// us a GPU and the pipeline itself went wrong.
    fail_after_assignment: bool,
    delay: Duration,
    calls: Arc<Mutex<Vec<Call>>>,
}

#[derive(Clone, Copy)]
struct Call {
    name: &'static str,
    timeout: Duration,
    budget: Option<Duration>,
    at: Instant,
}

impl RecordingSeparator {
    fn new(name: &'static str, calls: Arc<Mutex<Vec<Call>>>) -> Self {
        Self {
            name,
            warm: false,
            fail: false,
            fail_after_assignment: false,
            delay: Duration::ZERO,
            calls,
        }
    }

    fn failing(mut self) -> Self {
        self.fail = true;
        self
    }

    fn failing_after_assignment(mut self) -> Self {
        self.fail_after_assignment = true;
        self
    }

    fn warm(mut self) -> Self {
        self.warm = true;
        self
    }

    fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

impl RecordingSeparator {
    fn execute(
        &self,
        request: VocalSeparationRequest,
    ) -> Pin<Box<dyn Future<Output = Result<SeparatedAudio, VocalSeparationError>> + Send>> {
        let fail = self.fail;
        let delay = self.delay;
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if fail {
                return Err(VocalSeparationError::ColabUnavailable);
            }
            tokio::fs::write(&request.output_path, b"separated").await.unwrap();
            Ok(SeparatedAudio {
                duration_secs: 12,
                size_bytes: 9,
            })
        })
    }
}

impl VocalSeparator for RecordingSeparator {
    fn warm_instance_available(&self) -> Pin<Box<dyn Future<Output = bool> + Send>> {
        let warm = self.warm;
        Box::pin(async move { warm })
    }

    fn separate_with_assignment_budget(
        &self,
        request: VocalSeparationRequest,
        budget: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<SeparatedAudio, VocalSeparationError>> + Send>> {
        self.calls.lock().unwrap().push(Call {
            name: self.name,
            timeout: request.timeout,
            budget: Some(budget),
            at: Instant::now(),
        });
        let this = self.clone();
        Box::pin(async move {
            if this.fail_after_assignment {
                // A GPU was assigned: the error comes from the work on it,
                // not from the short assignment window.
                tokio::time::sleep(budget + Duration::from_millis(20)).await;
                return Err(VocalSeparationError::SeparationFailed);
            }
            this.execute(request).await
        })
    }

    fn separate(
        &self,
        request: VocalSeparationRequest,
    ) -> Pin<Box<dyn Future<Output = Result<SeparatedAudio, VocalSeparationError>> + Send>> {
        self.calls.lock().unwrap().push(Call {
            name: self.name,
            timeout: request.timeout,
            budget: None,
            at: Instant::now(),
        });
        self.execute(request)
    }
}

fn request(timeout: Duration) -> VocalSeparationRequest {
    VocalSeparationRequest {
        source_path: std::path::PathBuf::from("/tmp/source.mp3"),
        output_path: std::path::PathBuf::from("/tmp/out.mp3"),
        mode: VocalSeparationMode::Coros,
        timeout,
    }
}

#[tokio::test]
async fn colab_gets_only_its_assignment_budget_then_vast_finishes_the_request() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone())
        .failing()
        .with_delay(Duration::from_millis(120));
    let vast = RecordingSeparator::new("vast", calls.clone());
    // Colab's own adapter reserves half of its request for the pipeline, so
    // 2x the configured budget leaves ~60s for GPU assignment by default.
    let composed = FallbackVocalSeparator::new(
        Arc::new(colab),
        Some(Arc::new(vast)),
        Duration::from_millis(50),
    );
    let started = Instant::now();
    let result = composed
        .separate(request(Duration::from_secs(10)))
        .await
        .expect("Vast completes the separation");
    assert_eq!(result.duration_secs, 12);

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].name, "colab");
    assert_eq!(calls[0].budget, Some(Duration::from_millis(50)));
    assert_eq!(calls[0].timeout, Duration::from_secs(10));
    assert_eq!(calls[1].name, "vast");
    assert!(
        calls[1].at.duration_since(started) >= Duration::from_millis(95),
        "Vast must start only after the Colab budget elapsed"
    );
    assert!(calls[1].timeout <= Duration::from_secs(10));
    assert!(calls[1].timeout > Duration::from_secs(9));
}

#[tokio::test]
async fn assigned_colab_gpu_keeps_its_full_pipeline_deadline() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    // Colab assigns after the short budget but still has time to finish: S4
    // says a GPU Google actually gave us must not be thrown away.
    let colab = RecordingSeparator::new("colab", calls.clone())
        .with_delay(Duration::from_millis(120));
    let vast = RecordingSeparator::new("vast", calls.clone());
    let composed = FallbackVocalSeparator::new(
        Arc::new(colab),
        Some(Arc::new(vast)),
        Duration::from_millis(50),
    );
    let result = composed
        .separate(request(Duration::from_secs(10)))
        .await
        .expect("Colab pipeline finishes");
    assert_eq!(result.duration_secs, 12);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "Vast must not be used after Colab assigns");
    assert_eq!(calls[0].name, "colab");
    assert_eq!(calls[0].budget, Some(Duration::from_millis(50)));
    assert_eq!(calls[0].timeout, Duration::from_secs(10));
}

#[tokio::test]
async fn warm_vast_instance_is_preferred_over_colab() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone()).failing();
    let vast = RecordingSeparator::new("vast", calls.clone()).warm();
    let composed =
        FallbackVocalSeparator::new(Arc::new(colab), Some(Arc::new(vast)), Duration::from_millis(50));
    composed
        .separate(request(Duration::from_secs(30)))
        .await
        .expect("warm Vast separates");
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "vast");
    assert_eq!(calls[0].timeout, Duration::from_secs(30));
}

#[tokio::test]
async fn no_vast_key_keeps_the_existing_colab_only_behaviour() {
    unsafe { std::env::remove_var("VAST_API_KEY") };
    let tmp = TempDir::new().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone());
    let composed = FallbackVocalSeparator::from_env(
        Arc::new(colab),
        tmp.path().join("data"),
        Arc::new(Semaphore::new(1)),
    );
    assert!(!composed.has_vast());
    composed
        .separate(request(Duration::from_secs(123)))
        .await
        .expect("Colab still succeeds");
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].timeout, Duration::from_secs(123));
    unsafe { std::env::remove_var("VAST_API_KEY") };
}

#[tokio::test]
async fn both_providers_failing_surfaces_the_colab_unavailable_code() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone()).failing();
    let vast = RecordingSeparator::new("vast", calls.clone()).failing();
    let composed =
        FallbackVocalSeparator::new(Arc::new(colab), Some(Arc::new(vast)), Duration::ZERO);
    let err = composed
        .separate(request(Duration::from_secs(10)))
        .await
        .unwrap_err();
    assert_eq!(err, VocalSeparationError::ColabUnavailable);
    assert_eq!(err.code(), "colab_unavailable");
}

#[test]
fn no_gpu_message_is_honest_and_keeps_the_error_code() {
    let err = VocalSeparationError::ColabUnavailable;
    const EXPECTED: &str =
        "No hay GPU disponible ahora mismo en los proveedores; inténtalo de nuevo en unos minutos.";
    assert_eq!(err.code(), "colab_unavailable");
    assert_eq!(err.message(), EXPECTED);
    assert_eq!(err.to_string(), EXPECTED);
    assert!(!err.message().to_lowercase().contains("cuota"));
    assert!(!err.message().to_lowercase().contains("agot"));
}

/// S1: a failure AFTER Colab got a GPU is not the end of the turn. Vast takes
/// over with whatever time is left, without a second Colab assignment.
#[tokio::test]
async fn colab_failure_after_gpu_assignment_falls_through_to_vast() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone()).failing_after_assignment();
    let vast = RecordingSeparator::new("vast", calls.clone());
    let composed = FallbackVocalSeparator::new(
        Arc::new(colab),
        Some(Arc::new(vast)),
        Duration::from_millis(50),
    );

    let result = composed
        .separate(request(Duration::from_secs(10)))
        .await
        .expect("Vast finishes the separation");
    assert_eq!(result.duration_secs, 12);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "one Colab attempt, then one Vast attempt");
    assert_eq!(calls[0].name, "colab");
    assert_eq!(calls[0].budget, Some(Duration::from_millis(50)));
    assert_eq!(calls[1].name, "vast");
    assert!(calls[1].timeout < Duration::from_secs(10));
    assert!(calls[1].timeout > Duration::from_secs(9));
}

/// eprintln! from the library cannot be captured in-process; this ignored
/// helper is invoked as a child by the assertion below.
#[tokio::test]
#[ignore = "invoked by fallback_logs_post_assignment_fallthrough"]
async fn fallback_post_assignment_log_helper() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone()).failing_after_assignment();
    let vast = RecordingSeparator::new("vast", calls.clone());
    let composed = FallbackVocalSeparator::new(
        Arc::new(colab),
        Some(Arc::new(vast)),
        Duration::from_millis(50),
    );
    composed
        .separate(request(Duration::from_secs(10)))
        .await
        .expect("Vast finishes the separation");
}

#[test]
fn fallback_logs_post_assignment_fallthrough() {
    let exe = std::env::current_exe().unwrap();
    let output = Command::new(exe)
        .args([
            "--exact",
            "fallback_post_assignment_log_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "helper failed: {stderr}");
    assert!(
        stderr.contains("[fallback] INFO colab failed after"),
        "the fall-through decision must be logged: {stderr}"
    );
    assert!(
        stderr.contains("reason=separation_failed"),
        "the failure reason must be logged: {stderr}"
    );
    assert!(
        stderr.contains("trying Vast with"),
        "the remaining time must be logged: {stderr}"
    );
}

/// S7: the fallback composition reports `gpu_search` before the Colab/Vast
/// selection, through the task-local progress sink.
#[tokio::test]
async fn fallback_reports_gpu_search_before_provider_selection() {
    use shirley_show::infra::vocal::progress::{SEPARATION_PROGRESS, SeparationProgress};

    struct Recorder {
        events: Arc<Mutex<Vec<(String, String)>>>,
    }
    impl SeparationProgress for Recorder {
        fn stage(&self, stage: &str, label: &str) {
            self.events
                .lock()
                .unwrap()
                .push((stage.to_string(), label.to_string()));
        }
    }

    let calls = Arc::new(Mutex::new(Vec::new()));
    let colab = RecordingSeparator::new("colab", calls.clone()).failing();
    let vast = RecordingSeparator::new("vast", calls.clone());
    let composed =
        FallbackVocalSeparator::new(Arc::new(colab), Some(Arc::new(vast)), Duration::from_millis(50));

    let events = Arc::new(Mutex::new(Vec::new()));
    let recorder = Recorder {
        events: events.clone(),
    };
    let result = SEPARATION_PROGRESS
        .scope(
            Arc::new(recorder) as Arc<dyn SeparationProgress>,
            async move { composed.separate(request(Duration::from_secs(10))).await },
        )
        .await
        .expect("Vast finishes the separation");
    assert_eq!(result.duration_secs, 12);
    let events = events.lock().unwrap().clone();
    assert_eq!(
        events.first().map(|(s, l)| (s.as_str(), l.as_str())),
        Some(("gpu_search", "Buscando GPU")),
        "the first reported stage must be the GPU search: {events:?}"
    );
}
