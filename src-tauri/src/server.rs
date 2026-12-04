//! Runs the engine (llama-server) as a hidden background process and tracks whether it is
//! ready to chat: Stopped -> Starting -> Loading -> Testing -> Ready (or Error).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter};
use tokio::process::{Child, Command};

use crate::engine::Installed;
use crate::paths::Paths;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Stopped,
    Starting,
    Loading,
    Testing,
    Ready,
    Error,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub phase: Phase,
    pub message: String,
    pub model: Option<String>,
    pub engine: Option<String>,
}

impl Status {
    fn stopped() -> Self {
        Status { phase: Phase::Stopped, message: "The AI is stopped.".into(), model: None, engine: None }
    }
}

pub struct Server {
    child: tokio::sync::Mutex<Option<Child>>,
    port: Mutex<u16>,
    /// Random key for this engine session: only Lychnos knows it, so other programs on the PC
    /// (or a web page in the browser) cannot use the local AI.
    key: Mutex<String>,
    status: Mutex<Status>,
    /// Bumped on every start/stop, so an older start that is still waiting gives up.
    run: AtomicU64,
}

pub struct StartArgs {
    pub engine: Installed,
    pub model_id: String,
    pub model_name: String,
    pub model_path: PathBuf,
    /// Already checked against the model's limit and the free memory (context.rs).
    pub ctx_size: u32,
    /// Shown to the user when the context differs from what they chose.
    pub note: Option<String>,
}

const LOAD_TIMEOUT: Duration = Duration::from_secs(20 * 60);

impl Server {
    pub fn new() -> Self {
        Server {
            child: tokio::sync::Mutex::new(None),
            port: Mutex::new(0),
            key: Mutex::new(String::new()),
            status: Mutex::new(Status::stopped()),
            run: AtomicU64::new(0),
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// Base URL of the OpenAI-compatible API and its access key, only when the model is ready.
    pub fn api(&self) -> Option<(String, String)> {
        (self.status().phase == Phase::Ready).then(|| {
            (format!("http://127.0.0.1:{}/v1", *self.port.lock().unwrap()), self.key.lock().unwrap().clone())
        })
    }

    fn set(&self, app: &AppHandle, phase: Phase, message: impl Into<String>, args: Option<&StartArgs>) {
        let mut s = self.status.lock().unwrap();
        s.phase = phase;
        s.message = message.into();
        if let Some(a) = args {
            s.model = Some(a.model_id.clone());
            s.engine = Some(a.engine.id.clone());
        }
        if phase == Phase::Stopped {
            s.model = None;
            s.engine = None;
        }
        let _ = app.emit("engine-status", s.clone());
    }

    /// Starts the engine with a model and waits until it has answered a test question.
    /// Progress is reported through `engine-status` events.
    pub async fn start(&self, app: &AppHandle, http: &reqwest::Client, paths: &Paths, args: StartArgs) -> Result<()> {
        self.kill().await;
        let run = self.run.fetch_add(1, Ordering::SeqCst) + 1;
        let result = self.start_inner(app, http, paths, &args, run).await;
        if let Err(e) = &result {
            if self.run.load(Ordering::SeqCst) == run {
                self.kill().await;
                self.set(app, Phase::Error, format!("{e:#}"), Some(&args));
            }
        }
        result
    }

    async fn start_inner(&self, app: &AppHandle, http: &reqwest::Client, paths: &Paths, a: &StartArgs, run: u64) -> Result<()> {
        self.set(app, Phase::Starting, "Starting the engine…", Some(a));
        let port = free_port()?;
        *self.port.lock().unwrap() = port;

        // The first-run preview keeps its own log and PID files, so it never disturbs the real ones.
        let log_path = paths.logs().join(if crate::paths::is_preview() { "engine-preview.log" } else { "engine.log" });
        let log = fs::File::create(&log_path).context("cannot create the engine log")?;
        let key = new_key()?;
        *self.key.lock().unwrap() = key.clone();
        let mut cmd = Command::new(a.engine.server_exe());
        // llama.cpp reads many settings from LLAMA_* / GGML_* environment variables (some enable tools,
        // remote connections or extra keys). Settings made on this PC for other llama.cpp uses must not
        // silently reconfigure Lychnos's private engine, so none are passed on.
        for (k, _) in std::env::vars_os() {
            let k_upper = k.to_string_lossy().to_ascii_uppercase();
            if k_upper.starts_with("LLAMA_") || k_upper.starts_with("GGML_") {
                cmd.env_remove(&k);
            }
        }
        // Passed through the environment rather than the command line, which other programs can read.
        cmd.env("LLAMA_API_KEY", &key);
        cmd.arg("--model").arg(&a.model_path)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["--ctx-size", &a.ctx_size.to_string()])
            // One conversation at a time: a single slot keeps the whole context for it and
            // avoids extra working buffers.
            .args(["--parallel", "1"])
            .args(["--alias", &a.model_id])
            .arg("--jinja")
            .arg("--no-webui") // llama.cpp's own chat page isn't used
            .current_dir(&a.engine.bin_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // no console window
        let child = cmd.spawn().context("cannot start the engine")?;
        // Windows ends the engine automatically when Lychnos ends, however it ends (closed,
        // crashed or killed), so it can never be left running in the background.
        #[cfg(windows)]
        if let Some(h) = child.raw_handle() {
            if let Err(e) = tie_to_app_lifetime(h) {
                eprintln!("could not tie the engine to the app's lifetime: {e}");
            }
        }
        if let Some(pid) = child.id() {
            let _ = fs::write(pid_file(paths), pid.to_string());
        }
        *self.child.lock().await = Some(child);

        self.set(app, Phase::Loading, format!("Loading {} into memory…", a.model_name), Some(a));
        let health = format!("http://127.0.0.1:{port}/health");
        let started = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if self.run.load(Ordering::SeqCst) != run {
                return Ok(()); // stopped or restarted meanwhile
            }
            if let Some(child) = self.child.lock().await.as_mut() {
                if let Ok(Some(code)) = child.try_wait() {
                    bail!("the engine stopped while loading ({code}). {}", log_tail(&log_path));
                }
            }
            if let Ok(r) = http.get(&health).bearer_auth(&key).timeout(Duration::from_secs(2)).send().await {
                if r.status().is_success() {
                    break;
                }
            }
            if started.elapsed() > LOAD_TIMEOUT {
                bail!("the model took too long to load. {}", log_tail(&log_path));
            }
        }

        self.set(app, Phase::Testing, "Checking that the model answers…", Some(a));
        let resp = http
            .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
            .bearer_auth(&key)
            .timeout(Duration::from_secs(5 * 60))
            .json(&json!({
                "model": a.model_id,
                "messages": [{"role": "user", "content": "Reply with just: OK"}],
                "max_tokens": 8
            }))
            .send()
            .await
            .context("the test question failed")?;
        if !resp.status().is_success() {
            bail!("the test question failed (HTTP {}). {}", resp.status(), log_tail(&log_path));
        }
        let body: serde_json::Value = resp.json().await?;
        if body["choices"].as_array().map_or(true, |c| c.is_empty()) {
            bail!("the model gave no answer to the test question");
        }
        if self.run.load(Ordering::SeqCst) != run {
            return Ok(());
        }
        let mut msg = format!("{} is ready · {} context", a.model_name, crate::context::label(a.ctx_size));
        if let Some(n) = &a.note {
            msg.push_str(&format!(" ({n})"));
        }
        self.set(app, Phase::Ready, msg, Some(a));
        Ok(())
    }

    /// Shows a start-up problem found before the engine was launched (e.g. not enough memory).
    pub fn report_error(&self, app: &AppHandle, message: &str, model: &str, engine: &str) {
        {
            let mut s = self.status.lock().unwrap();
            s.model = Some(model.into());
            s.engine = Some(engine.into());
        }
        self.set(app, Phase::Error, message, None);
    }

    pub async fn stop(&self, app: &AppHandle, paths: &Paths) {
        self.run.fetch_add(1, Ordering::SeqCst);
        self.kill().await;
        let _ = fs::remove_file(pid_file(paths));
        self.set(app, Phase::Stopped, "The AI is stopped.", None);
    }

    async fn kill(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
    }

    /// Blocking variant for app shutdown.
    pub fn kill_now(&self) {
        if let Ok(mut guard) = self.child.try_lock() {
            if let Some(child) = guard.as_mut() {
                let _ = child.start_kill();
            }
        }
    }
}

fn pid_file(paths: &Paths) -> PathBuf {
    paths.logs().join(if crate::paths::is_preview() { "engine-preview.pid" } else { "engine.pid" })
}

/// If the app crashed last time, its engine may still be running and holding memory.
pub fn kill_leftover(paths: &Paths) {
    let file = pid_file(paths);
    let Some(pid) = fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<u32>().ok()) else {
        return;
    };
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    if let Some(p) = sys.process(pid) {
        // Only Lychnos's own engine (its program lives in our engines folder), never an unrelated
        // process that happens to reuse the same process number.
        let engines = paths.engines().to_string_lossy().to_lowercase();
        let ours = p.exe().is_some_and(|exe| exe.to_string_lossy().to_lowercase().starts_with(&engines));
        if ours {
            p.kill();
        }
    }
    let _ = fs::remove_file(file);
}

/// Puts the engine process in a Windows "job" that kills its processes when the job's last
/// handle closes. Lychnos holds that handle for its whole life and never closes it, so the
/// handle (and the engine) only goes away when the Lychnos process itself ends.
#[cfg(windows)]
fn tie_to_app_lifetime(process: std::os::windows::io::RawHandle) -> windows::core::Result<()> {
    use std::sync::OnceLock;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    // Stored as an integer: the handle is process-wide and never closed.
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = match JOB.get() {
        Some(j) => HANDLE(*j as *mut _),
        None => unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null())?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            HANDLE(*JOB.get_or_init(|| job.0 as usize) as *mut _)
        },
    };
    unsafe { AssignProcessToJobObject(job, HANDLE(process as *mut _)) }
}

/// A new random access key (256 bits from the operating system's secure random generator).
fn new_key() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("cannot create an access key: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").context("no free network port")?;
    Ok(l.local_addr()?.port())
}

/// The last meaningful lines of the engine log, to explain failures.
pub fn log_tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = &lines[lines.len().saturating_sub(4)..];
    if tail.is_empty() {
        String::new()
    } else {
        format!("Last log lines: {}", tail.join(" | "))
    }
}
