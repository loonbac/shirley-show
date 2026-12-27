use std::fs::{self, File};
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{self, AsyncReadExt};
use tokio::process::Command;

use crate::domain::youtube_url::YouTubeUrl;
use crate::ports::youtube_downloader::{
    DownloadedYoutubeAudio, YoutubeDownloadError, YoutubeDownloadTarget, YoutubeDownloader,
};

use super::purge_youtube_attempt::purge_youtube_attempt;
use super::resolve_youtube_binary::{resolve_youtube_binary, run_preflight_check};
use super::youtube_process_guard::YoutubeProcessGuard;

#[derive(Debug, Clone)]
pub struct ProcessYoutubeDownloaderConfig {
    pub yt_dlp_bin: Option<PathBuf>,
    /// Cookies file forwarded as --cookies only when it exists on disk.
    pub cookies_path: Option<PathBuf>,
    /// Proxy forwarded as --proxy when set.
    pub proxy: Option<String>,
    pub timeout: Duration,
}

impl Default for ProcessYoutubeDownloaderConfig {
    fn default() -> Self {
        Self {
            yt_dlp_bin: None,
            cookies_path: None,
            proxy: None,
            timeout: Duration::from_secs(90),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessYoutubeDownloader {
    config: ProcessYoutubeDownloaderConfig,
}

impl ProcessYoutubeDownloader {
    pub fn new(config: ProcessYoutubeDownloaderConfig) -> Self {
        Self { config }
    }
}

#[derive(serde::Deserialize)]
struct YtDlpMetadata {
    title: Option<String>,
    duration: Option<f64>,
    is_live: Option<bool>,
    live_status: Option<String>,
}

#[derive(serde::Deserialize)]
struct FfprobeFormat {
    duration: Option<serde_json::Value>,
}

#[derive(serde::Deserialize)]
struct FfprobeOutput {
    format: Option<FfprobeFormat>,
}

impl YoutubeDownloader for ProcessYoutubeDownloader {
    fn download(
        &self,
        url: YouTubeUrl,
        target: YoutubeDownloadTarget,
    ) -> Pin<Box<dyn Future<Output = Result<DownloadedYoutubeAudio, YoutubeDownloadError>> + Send>>
    {
        let this = self.clone();

        Box::pin(async move {
            // Bot-wall rotation: when YouTube rejects the egress IP, retry
            // with a fresh sticky proxy session (and another country on the
            // last attempts) instead of failing the download outright.
            let mut last_err = YoutubeDownloadError::DownloadFailed;
            for attempt in 0..7u32 {
                let proxy_override = if attempt == 0 {
                    None
                } else {
                    this.config
                        .proxy
                        .as_ref()
                        .map(|p| rotate_proxy_url(p, attempt))
                };
                let (result, bot_walled) = this
                    .download_attempt(url.clone(), target.clone(), proxy_override)
                    .await;
                match result {
                    Ok(v) => return Ok(v),
                    Err(e) => {
                        last_err = e;
                        if !bot_walled || this.config.proxy.is_none() {
                            return Err(last_err);
                        }
                    }
                }
            }
            Err(last_err)
        })
    }
}

impl ProcessYoutubeDownloader {
    async fn download_attempt(
        &self,
        url: YouTubeUrl,
        target: YoutubeDownloadTarget,
        proxy_override: Option<String>,
    ) -> (Result<DownloadedYoutubeAudio, YoutubeDownloadError>, bool) {
        let config = {
            let mut c = self.config.clone();
            if let Some(p) = proxy_override {
                c.proxy = Some(p);
            }
            c
        };
        let bot_cell = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let bot_cell_inner = bot_cell.clone();
        let result: Result<DownloadedYoutubeAudio, YoutubeDownloadError> = async move {
            let bot_cell = bot_cell_inner;

            let _ = fs::create_dir_all(&target.staging_dir);

            // 1. Resolve binary
            let binary = resolve_youtube_binary(config.yt_dlp_bin.as_deref())?;

            // 2. Preflight checks for ffmpeg and ffprobe
            run_preflight_check("ffmpeg", binary.prepended_path.as_deref()).await?;
            run_preflight_check("ffprobe", binary.prepended_path.as_deref()).await?;

            // 3. Build command
            let mut cmd = Command::new(&binary.program);
            cmd.current_dir(&target.staging_dir);

            if let Some(prepend) = &binary.prepended_path {
                let current_path = std::env::var_os("PATH").unwrap_or_default();
                let mut new_path = prepend.as_os_str().to_os_string();
                new_path.push(":");
                new_path.push(&current_path);
                cmd.env("PATH", new_path);
            }

            cmd.args([
                "--no-config",
                "--no-playlist",
                "-f",
                "bestaudio[ext=m4a]/bestaudio",
                "--extract-audio",
                "--audio-format",
                "best",
                "--max-filesize",
                "100M",
                "--match-filter",
                "!is_live & duration <= 1200",
                "--no-simulate",
                "--no-progress",
                "--print-json",
                "--output",
                &format!("{}.%(ext)s", target.stage_id),
                url.canonical_url(),
            ]);

            // Cookies/proxy help when YouTube bot-walls the server IP:
            // a real session cookies file (when the operator drops one at
            // cookies_path) or a configured proxy gets past the check that
            // otherwise rejects datacenter-IP extraction outright.
            // A configured proxy wins over cookies: session cookies are bound
            // to the egress IP they were created on, and presenting them from
            // a different exit IP makes YouTube withhold media formats
            // (verified in production: proxy alone downloads, proxy+cookies
            // from another IP gets only storyboard images).
            let proxy_set = config
                .proxy
                .as_ref()
                .is_some_and(|proxy| !proxy.trim().is_empty());
            if !proxy_set {
                if let Some(cookies) = &config.cookies_path {
                    if cookies.exists() {
                        cmd.arg("--cookies").arg(cookies);
                    }
                }
            }
            if let Some(proxy) = &config.proxy {
                if !proxy.trim().is_empty() {
                    cmd.arg("--proxy").arg(proxy);
                }
            }

            cmd.stdin(Stdio::null());
            cmd.stdout(Stdio::piped());
            cmd.stderr(Stdio::piped());

            let child = cmd.spawn().map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => YoutubeDownloadError::DownloaderNotConfigured,
                _ => YoutubeDownloadError::DownloadFailed,
            })?;

            let mut guard = YoutubeProcessGuard::new(
                child,
                target.staging_dir.clone(),
                target.stage_id.clone(),
            );

            let mut stdout_pipe = guard
                .child_mut()
                .and_then(|c| c.stdout.take())
                .ok_or(YoutubeDownloadError::DownloadFailed)?;
            let mut stderr_pipe = guard
                .child_mut()
                .and_then(|c| c.stderr.take())
                .ok_or(YoutubeDownloadError::DownloadFailed)?;

            // Drain stdout and stderr concurrently with child execution by spawning reader tasks before wait
            let stdout_task = tokio::spawn(async move {
                let mut stdout_buf = Vec::new();
                let mut stdout_take = (&mut stdout_pipe).take(1024 * 1024);
                let _ = stdout_take.read_to_end(&mut stdout_buf).await;
                let mut sink = io::sink();
                let _ = io::copy(&mut stdout_pipe, &mut sink).await;
                stdout_buf
            });

            let stderr_task = tokio::spawn(async move {
                let mut stderr_buf = Vec::new();
                let mut stderr_take = (&mut stderr_pipe).take(1024 * 1024);
                let _ = stderr_take.read_to_end(&mut stderr_buf).await;
                let mut sink = io::sink();
                let _ = io::copy(&mut stderr_pipe, &mut sink).await;
                stderr_buf
            });

            let wait_fut = async {
                let status = match guard.child_mut() {
                    Some(c) => c.wait().await,
                    None => {
                        return Err(YoutubeDownloadError::DownloadFailed);
                    }
                };

                let stdout_buf = stdout_task.await.unwrap_or_default();
                let stderr_buf = stderr_task.await.unwrap_or_default();
                Ok((status, stdout_buf, stderr_buf))
            };

            let execution_result = match tokio::time::timeout(config.timeout, wait_fut).await {
                Ok(res) => res,
                Err(_) => {
                    guard.kill_and_wait().await;
                    return Err(YoutubeDownloadError::DownloadTimeout);
                }
            };

            let (status, stdout_buf, stderr_buf) = match execution_result {
                Ok(data) => data,
                Err(err) => {
                    guard.kill_and_wait().await;
                    return Err(err);
                }
            };

            let stdout_str = String::from_utf8_lossy(&stdout_buf);
            let stderr_str = String::from_utf8_lossy(&stderr_buf);

            let status_ok = match status {
                Ok(s) => s.success(),
                Err(_) => false,
            };
            if !status_ok {
                guard.kill_and_wait().await;
                if stderr_str.contains("duration <= 1200")
                    || stdout_str.contains("duration <= 1200")
                {
                    return Err(YoutubeDownloadError::DurationExceeded);
                }
                if stderr_str.contains("max-filesize") || stdout_str.contains("max-filesize") {
                    return Err(YoutubeDownloadError::FileSizeExceeded);
                }
                if stderr_str.contains("not a bot")
                    || stdout_str.contains("not a bot")
                    || stderr_str.contains("Only images are available")
                    || stderr_str.contains("HTTP Error 403")
                    || stdout_str.contains("HTTP Error 403")
                {
                    bot_cell.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                return Err(YoutubeDownloadError::DownloadFailed);
            }

            // 4. Parse last JSON line from stdout
            let mut metadata: Option<YtDlpMetadata> = None;
            for line in stdout_str.lines().rev() {
                let trimmed = line.trim();
                if trimmed.starts_with('{')
                    && trimmed.ends_with('}')
                    && let Ok(meta) = serde_json::from_str::<YtDlpMetadata>(trimmed)
                {
                    metadata = Some(meta);
                    break;
                }
            }

            let meta = metadata.ok_or(YoutubeDownloadError::DownloadFailed)?;

            if meta.is_live == Some(true)
                || matches!(
                    meta.live_status.as_deref(),
                    Some("is_live" | "is_upcoming" | "post_live")
                )
            {
                guard.kill_and_wait().await;
                return Err(YoutubeDownloadError::DownloadFailed);
            }

            if let Some(dur) = meta.duration
                && dur > 1200.0
            {
                guard.kill_and_wait().await;
                return Err(YoutubeDownloadError::DurationExceeded);
            }

            // 5. Verify original-audio output file on disk (no transcode:
            // the best audio stream is kept as-is, preferring AAC/M4A).
            let audio_path = ["m4a", "mp3", "opus", "webm", "ogg"]
                .iter()
                .map(|ext| target.staging_dir.join(format!("{}.{}", target.stage_id, ext)))
                .find(|p| p.is_file());
            let audio_path = match audio_path {
                Some(p) => p,
                None => {
                    guard.kill_and_wait().await;
                    return Err(YoutubeDownloadError::DownloadFailed);
                }
            };
            let file_metadata = match fs::metadata(&audio_path) {
                Ok(m) if m.is_file() => m,
                _ => {
                    guard.kill_and_wait().await;
                    return Err(YoutubeDownloadError::DownloadFailed);
                }
            };

            let file_size = file_metadata.len();
            if file_size == 0 {
                guard.kill_and_wait().await;
                return Err(YoutubeDownloadError::InvalidAudioOutput);
            }
            if file_size > 104_857_600 {
                guard.kill_and_wait().await;
                return Err(YoutubeDownloadError::FileSizeExceeded);
            }

            // Verify magic bytes for the container yt-dlp actually produced
            let mut header = [0u8; 128];
            let mut mp3_file = File::open(&audio_path).map_err(|_| {
                purge_youtube_attempt(&target.staging_dir, &target.stage_id);
                YoutubeDownloadError::InvalidAudioOutput
            })?;
            let bytes_read = mp3_file.read(&mut header).unwrap_or(0);
            drop(mp3_file);

            let is_id3 = bytes_read >= 3 && &header[0..3] == b"ID3";
            let is_sync = bytes_read >= 2 && header[0] == 0xFF && (header[1] & 0xE0) == 0xE0;
            let ext = audio_path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let magic_ok = match ext {
                "m4a" => bytes_read >= 8 && &header[4..8] == b"ftyp",
                "opus" | "ogg" => bytes_read >= 4 && &header[0..4] == b"OggS",
                "webm" => {
                    bytes_read >= 4
                        && header[0] == 0x1A
                        && header[1] == 0x45
                        && header[2] == 0xDF
                        && header[3] == 0xA3
                }
                _ => is_id3 || is_sync,
            };
            if !magic_ok {
                guard.kill_and_wait().await;
                return Err(YoutubeDownloadError::InvalidAudioOutput);
            }

            // 6. Real duration verification using ffprobe
            let ffprobe_duration =
                run_ffprobe_duration(&audio_path, binary.prepended_path.as_deref()).await;
            let duration_secs = match ffprobe_duration {
                Ok(dur) if dur > 0.0 && dur <= 1200.0 => dur.ceil() as u32,
                _ => {
                    guard.kill_and_wait().await;
                    return Err(YoutubeDownloadError::DurationExceeded);
                }
            };

            // 7. Atomic rename to .part
            let part_path = target.staging_dir.join(format!("{}.part", target.stage_id));
            if fs::rename(&audio_path, &part_path).is_err() {
                guard.kill_and_wait().await;
                return Err(YoutubeDownloadError::DownloadFailed);
            }

            // 8. Disarm guard on success
            guard.disarm();

            let title = meta
                .title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| url.video_id().to_string());

            Ok(DownloadedYoutubeAudio {
                title,
                duration_secs,
                size_bytes: file_size,
            })
        }
        .await;
        (result, bot_cell.load(std::sync::atomic::Ordering::SeqCst))
    }
}

async fn run_ffprobe_duration(
    audio_path: &Path,
    prepended_path: Option<&Path>,
) -> Result<f64, ()> {
    let mut cmd = Command::new("ffprobe");

    if let Some(prepend) = prepended_path {
        let current_path = std::env::var_os("PATH").unwrap_or_default();
        let mut new_path = prepend.as_os_str().to_os_string();
        new_path.push(":");
        new_path.push(&current_path);
        cmd.env("PATH", new_path);
    }

    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "a:0",
        "-show_entries",
        "format=duration",
        "-of",
        "json",
        audio_path.to_str().ok_or(())?,
    ]);

    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());

    let output = match tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => o,
        _ => return Err(()),
    };

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout).map_err(|_| ())?;
    let duration_val = parsed.format.and_then(|f| f.duration).ok_or(())?;

    match duration_val {
        serde_json::Value::Number(n) => n.as_f64().ok_or(()),
        serde_json::Value::String(s) => s.parse::<f64>().map_err(|_| ()),
        _ => Err(()),
    }
}

/// Rotate a DataImpulse-style proxy URL for retry attempt `attempt` (>= 1):
/// fresh sticky `sessid` every attempt, country rotates US -> US -> MX -> ES.
/// The password segment is preserved verbatim; only the username's
/// `cr.`/`sessid.` parameters are rewritten.
fn rotate_proxy_url(proxy: &str, attempt: u32) -> String {
    const COUNTRIES: [&str; 7] = ["us", "us", "mx", "es", "br", "ar", "es"];
    let country = COUNTRIES[(attempt as usize).min(COUNTRIES.len() - 1)];
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        % 100_000;
    let sessid = format!("shirley{}x{}", attempt, stamp);

    let Some((scheme, after)) = proxy.split_once("://") else {
        return proxy.to_string();
    };
    let (authority, path) = match after.find('/') {
        Some(i) => (&after[..i], &after[i..]),
        None => (after, ""),
    };
    let Some(at) = authority.rfind('@') else {
        return proxy.to_string();
    };
    let userinfo = &authority[..at];
    let hostport = &authority[at + 1..];
    let (user_raw, pass) = match userinfo.split_once(':') {
        Some((u, p)) => (u, Some(p)),
        None => (userinfo, None),
    };
    let user = percent_decode(user_raw);
    let mut segs: Vec<String> = user.split(';').map(|s| s.to_string()).collect();
    let mut seen_cr = false;
    let mut seen_sess = false;
    // The country directive rides inside the first segment
    // (`login__cr.pe;...`), not as its own segment: rewrite that suffix in
    // place. Appending a second `;cr.xx` leaves the original country in
    // force, which is why country rotation silently did nothing.
    if let Some(first) = segs.first_mut() {
        if let Some(pos) = first.find("__cr.") {
            first.truncate(pos);
            first.push_str(&format!("__cr.{country}"));
            seen_cr = true;
        }
    }
    for seg in segs.iter_mut().skip(1) {
        if let Some(_v) = seg.strip_prefix("cr.") {
            *seg = format!("cr.{country}");
            seen_cr = true;
        } else if let Some(_v) = seg.strip_prefix("sessid.") {
            *seg = format!("sessid.{sessid}");
            seen_sess = true;
        }
    }
    if !seen_cr {
        segs.push(format!("cr.{country}"));
    }
    if !seen_sess {
        segs.push(format!("sessid.{sessid}"));
    }
    let new_user = percent_encode_userinfo(&segs.join(";"));
    match pass {
        Some(pass) => format!("{scheme}://{new_user}:{pass}@{hostport}{path}"),
        None => format!("{scheme}://{new_user}@{hostport}{path}"),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_userinfo(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod rotate_proxy_tests {
    use super::rotate_proxy_url;

    #[test]
    fn rotation_changes_country_and_sessid_and_preserves_password() {
        let original = "http://login%5F1__cr.pe%3Bsessid.shirley1%3Bsessttl.30:p%40ss@dt.example:823";
        let rotated = rotate_proxy_url(original, 2);
        let decoded = urldecoded(&rotated);
        assert!(decoded.contains("__cr.mx"), "{decoded}");
        assert!(!decoded.contains("cr.pe"), "{decoded}");
        assert!(decoded.contains("sessid.shirley2x"), "{decoded}");
        assert!(decoded.contains(":p@ss@"), "{decoded}");
        assert!(rotated.contains(":p%40ss@"), "{rotated}");
        assert!(decoded.ends_with("@dt.example:823"), "{decoded}");
    }

    fn urldecoded(s: &str) -> String {
        super::percent_decode(s)
    }
}
