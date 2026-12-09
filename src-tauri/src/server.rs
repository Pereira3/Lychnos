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
    /// The loaded model can see images (its vision add-on is loaded).
    pub vision: bool,
    /// Context size the engine runs with (0 when stopped).
    pub ctx_size: u32,
}

impl Status {
    fn stopped() -> Self {
        Status { phase: Phase::Stopped, message: "No model currently running.".into(), model: None, engine: None, vision: false, ctx_size: 0 }
    }
}

/// The engines (llama.cpp, stable-diffusion.cpp) read many settings from LLAMA_* / GGML_* / SD_*
/// environment variables (some enable tools, downloads, remote connections or extra keys). Settings
/// made on this PC for other uses must not silently reconfigure Lychnos's private engines, so none are
/// passed on. Neither are Hugging Face tokens or proxy settings: the engines never go online for
/// Lychnos, so they have no use for them.
pub fn keep_engine_private(cmd: &mut tokio::process::Command) {
    for (k, _) in std::env::vars_os() {
        if is_engine_setting(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
}

pub fn is_engine_setting(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["LLAMA_", "GGML_", "SD_", "HF_", "HUGGING_FACE_", "HUGGINGFACE_"].iter().any(|p| n.starts_with(p))
        || matches!(n.as_str(), "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NO_PROXY")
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
    /// Vision add-on to load with the model, if any.
    pub mmproj: Option<PathBuf>,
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

    /// Like `api`, but also confirms right now that the engine is still running and still the one
    /// listening on the port, so a chat is never sent (with the key) to a program that took the port
    /// over after the engine stopped.
    pub async fn api_checked(&self) -> Result<(String, String), &'static str> {
        let (url, key) = self.api().ok_or("The AI is not ready yet.")?;
        let port = *self.port.lock().unwrap();
        let pid = {
            let mut guard = self.child.lock().await;
            let child = guard.as_mut().ok_or("The AI is not running. Press Start.")?;
            if !matches!(child.try_wait(), Ok(None)) {
                return Err("The AI engine has stopped. Press Start to run it again.");
            }
            child.id().ok_or("The AI engine has stopped. Press Start to run it again.")?
        };
        if !port_is_ours(port, pid) {
            return Err("Another program is answering on the AI engine's port, so nothing was sent. Press Start to restart the engine.");
        }
        Ok((url, key))
    }

    /// `set`, but only if no newer start/stop happened (checked while holding the status lock, so a
    /// newer run's status is never overwritten).
    fn set_if_run(&self, app: &AppHandle, run: u64, phase: Phase, message: impl Into<String>) {
        let mut s = self.status.lock().unwrap();
        if self.run.load(Ordering::SeqCst) != run || s.phase != Phase::Ready {
            return;
        }
        s.phase = phase;
        s.message = message.into();
        let _ = app.emit("engine-status", s.clone());
    }

    /// `set`, for a start in progress: only while it is still the current run, checked under the
    /// status lock (a stop or a newer start in the meantime must keep its own status).
    fn set_for_run(&self, app: &AppHandle, run: u64, phase: Phase, message: impl Into<String>, args: &StartArgs) {
        let s = self.status.lock().unwrap();
        if self.run.load(Ordering::SeqCst) != run {
            return;
        }
        self.apply(app, s, phase, message.into(), Some(args));
    }

    fn set(&self, app: &AppHandle, phase: Phase, message: impl Into<String>, args: Option<&StartArgs>) {
        let s = self.status.lock().unwrap();
        self.apply(app, s, phase, message.into(), args);
    }

    fn apply(&self, app: &AppHandle, mut s: std::sync::MutexGuard<'_, Status>, phase: Phase, message: String, args: Option<&StartArgs>) {
        s.phase = phase;
        s.message = message;
        if let Some(a) = args {
            s.model = Some(a.model_id.clone());
            s.engine = Some(a.engine.id.clone());
            s.vision = a.mmproj.is_some();
            s.ctx_size = a.ctx_size;
        }
        if phase == Phase::Stopped {
            s.model = None;
            s.engine = None;
            s.vision = false;
            s.ctx_size = 0;
        }
        let _ = app.emit("engine-status", s.clone());
    }

    /// Starts the engine with a model and waits until it has answered a test question.
    /// Progress is reported through `engine-status` events.
    /// Returns the id of this run, for `watch`.
    pub async fn start(&self, app: &AppHandle, http: &reqwest::Client, paths: &Paths, args: StartArgs) -> Result<u64> {
        self.kill().await;
        let run = self.run.fetch_add(1, Ordering::SeqCst) + 1;
        let result = self.start_inner(app, http, paths, &args, run).await;
        if let Err(e) = &result {
            if self.run.load(Ordering::SeqCst) == run {
                self.kill().await;
                self.set(app, Phase::Error, format!("{e:#}"), Some(&args));
            }
        }
        result.map(|()| run)
    }

    /// Watchdog step, called every few seconds after a start: reports when the engine stops on
    /// its own (crash, out of memory, killed from Task Manager) instead of leaving the app
    /// showing "Ready". Returns false when there is nothing more to watch.
    pub async fn watch(&self, app: &AppHandle, run: u64, log_path: &Path) -> bool {
        if self.run.load(Ordering::SeqCst) != run {
            return false; // stopped or restarted by the app
        }
        let mut guard = self.child.lock().await;
        let exited = match guard.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(code)) => Some(code.to_string()),
                Ok(None) => None,
                Err(e) => Some(e.to_string()),
            },
            None => return false,
        };
        let Some(code) = exited else { return true };
        if self.run.load(Ordering::SeqCst) != run {
            return false;
        }
        guard.take();
        drop(guard);
        self.set_if_run(app, run, Phase::Error, format!("The AI engine stopped unexpectedly ({code}). Press Start to run it again. {}", log_tail(log_path)));
        false
    }

    async fn start_inner(&self, app: &AppHandle, http: &reqwest::Client, paths: &Paths, a: &StartArgs, run: u64) -> Result<()> {
        self.set_for_run(app, run, Phase::Starting, "Starting the engine…", a);
        let port = free_port()?;

        let log_path = log_file(paths);
        let log = fs::File::create(&log_path).context("cannot create the engine log")?;
        let key = new_key()?;
        let mut cmd = Command::new(a.engine.server_exe());
        keep_engine_private(&mut cmd);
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
            .arg("--no-webui"); // llama.cpp's own chat page isn't used
        if let Some(p) = &a.mmproj {
            cmd.arg("--mmproj").arg(p);
        }
        cmd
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
        {
            // Stopped (or restarted) while the engine was being launched: this engine must not be kept,
            // or it would keep running, untracked, with the model in memory.
            let mut guard = self.child.lock().await;
            if self.run.load(Ordering::SeqCst) != run {
                let mut child = child;
                let _ = child.kill().await;
                return Ok(());
            }
            if let Some(pid) = child.id() {
                let _ = fs::write(pid_file(paths), pid.to_string());
            }
            *guard = Some(child);
            // Only the current start records its pid, port and key (a slower, older start can't overwrite them).
            *self.port.lock().unwrap() = port;
            *self.key.lock().unwrap() = key.clone();
        }

        self.set_for_run(app, run, Phase::Loading, format!("Loading {} into memory…", a.model_name), a);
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
            // /health needs no key, so the key is not sent until the port check below has passed.
            if let Ok(r) = http.get(&health).timeout(Duration::from_secs(2)).send().await {
                if r.status().is_success() {
                    break;
                }
            }
            if started.elapsed() > LOAD_TIMEOUT {
                bail!("the model took too long to load. {}", log_tail(&log_path));
            }
        }

        // Another program could have grabbed the port first and be answering in the engine's place;
        // make sure the one listening is our engine before giving it the session key.
        if self.run.load(Ordering::SeqCst) != run {
            return Ok(()); // stopped or restarted meanwhile: the key must not be sent
        }
        let pid = self.child.lock().await.as_ref().and_then(|c| c.id());
        let Some(pid) = pid else { bail!("the engine stopped while loading. {}", log_tail(&log_path)) };
        if !port_is_ours(port, pid) {
            bail!("another program is answering on the engine's port {port}, so Lychnos did not connect to it. Press Start to try again on a different port.");
        }
        if self.run.load(Ordering::SeqCst) != run {
            return Ok(());
        }

        self.set_for_run(app, run, Phase::Testing, "Checking that the model answers…", a);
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
        self.set_for_run(app, run, Phase::Ready, msg, a);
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
        self.set(app, Phase::Stopped, "No model currently running.", None);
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
pub(crate) fn tie_to_app_lifetime(process: std::os::windows::io::RawHandle) -> windows::core::Result<()> {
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
/// The engine's log. The first-run preview keeps its own, so it never disturbs the real one.
pub fn log_file(paths: &Paths) -> PathBuf {
    paths.logs().join(if crate::paths::is_preview() { "engine-preview.log" } else { "engine.log" })
}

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

/// True when every IPv4 listener on 127.0.0.1:`port` (or 0.0.0.0:`port`) belongs to process `pid`,
/// and there is at least one.
#[cfg(windows)]
fn port_is_ours(port: u16, pid: u32) -> bool {
    match listeners(port) {
        Some(owners) => !owners.is_empty() && owners.iter().all(|&p| p == pid),
        None => false, // could not read the table: fail closed
    }
}

#[cfg(not(windows))]
fn port_is_ours(_port: u16, _pid: u32) -> bool {
    true // Linux support is not done yet; a /proc check goes here then
}

/// Owning process ids of the IPv4 TCP listeners on `port` at 127.0.0.1 or 0.0.0.0.
#[cfg(windows)]
fn listeners(port: u16) -> Option<Vec<u32>> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    const AF_INET: u32 = 2;
    const NO_ERROR: u32 = 0;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    let mut size = 0u32;
    for _ in 0..4 {
        // u32 elements keep the buffer aligned for the table (which only has u32 fields).
        let mut buf = vec![0u32; (size as usize).div_ceil(4).max(1)];
        let mut len = (buf.len() * 4) as u32;
        let r = unsafe {
            GetExtendedTcpTable(Some(buf.as_mut_ptr().cast()), &mut len, false, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0)
        };
        if r == ERROR_INSUFFICIENT_BUFFER {
            size = len + 1024; // the table can grow between calls
            continue;
        }
        if r != NO_ERROR {
            return None;
        }
        let bytes = buf.len() * 4;
        let header = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        let row = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
        let n = buf[0] as usize;
        if header + n.checked_mul(row)? > bytes {
            return None;
        }
        let rows = unsafe {
            std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(header).cast::<MIB_TCPROW_OWNER_PID>(), n)
        };
        let loopback = u32::from_ne_bytes([127, 0, 0, 1]);
        return Some(
            rows.iter()
                .filter(|r| u16::from_be((r.dwLocalPort & 0xffff) as u16) == port)
                .filter(|r| r.dwLocalAddr == loopback || r.dwLocalAddr == 0)
                .map(|r| r.dwOwningPid)
                .collect(),
        );
    }
    None
}

#[cfg(all(test, windows))]
mod port_tests {
    #[test]
    fn finds_own_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(super::port_is_ours(port, std::process::id()));
        assert!(!super::port_is_ours(port, std::process::id() + 1));
        drop(l);
        assert!(!super::port_is_ours(port, std::process::id()), "no listener means not ours");
    }
}

#[cfg(test)]
mod tests {
    use super::is_engine_setting;

    #[test]
    fn engine_settings_and_credentials_are_not_passed_on() {
        for name in ["LLAMA_ARG_HF_REPO", "llama_api_key", "GGML_VK_VISIBLE_DEVICES", "SD_VK_DEVICE", "HF_TOKEN", "HF_ENDPOINT", "HUGGING_FACE_HUB_TOKEN", "https_proxy", "HTTP_PROXY", "NO_PROXY"] {
            assert!(is_engine_setting(name), "{name} must not reach the engines");
        }
        // What Windows programs need stays.
        for name in ["PATH", "SystemRoot", "TEMP", "USERPROFILE", "LOCALAPPDATA", "CUDA_PATH", "VK_ICD_FILENAMES"] {
            assert!(!is_engine_setting(name), "{name} must be kept");
        }
    }
}
