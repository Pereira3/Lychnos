//! Creating images (phase 3): image models for stable-diffusion.cpp and running its `sd-cli.exe`.
//!
//! `sd-cli` makes one image and exits: no server, no network port, nothing left running. The
//! description is passed in a file (not on the command line, which other programs can read).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tokio::io::AsyncReadExt;

use crate::download;
use crate::engine::{Build, Installed};
use crate::hardware::Hardware;
use crate::models::{fit, Fit};
use crate::paths::Paths;

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ImageModel {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub license: String,
    /// Where the license can be read.
    #[serde(default)]
    pub license_url: String,
    /// Memory needed while making an image (GB), measured: [at the full size, at the small size].
    #[serde(alias = "need_gb")]
    pub need_gb: [f64; 2],
    #[serde(alias = "gpu_score")]
    pub gpu_score: u32,
    #[serde(alias = "cpu_score")]
    pub cpu_score: u32,
    pub steps: u32,
    #[serde(alias = "cfg_scale")]
    pub cfg_scale: f32,
    #[serde(default)]
    pub sampler: Option<String>,
    /// Longest side of the image, in pixels: [full size (with a GPU), small size (CPU only, or to fit memory)].
    pub side: [u32; 2],
    pub files: Vec<Part>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    /// Which engine option the file is for: model, diffusion-model, vae or llm.
    pub part: String,
    pub repo: String,
    pub revision: String,
    pub file: String,
    pub sha256: String,
    #[serde(alias = "download_gb")]
    pub download_gb: f64,
}

impl ImageModel {
    /// Memory needed with this engine build: the full size with a GPU, the small size on CPU.
    pub fn need_for(&self, hw: &Hardware, build: Option<&Build>) -> f64 {
        if uses_gpu(hw, build) { self.need_gb[0] } else { self.need_gb[1] }
    }

    pub fn download_gb(&self) -> f64 {
        (self.files.iter().map(|f| f.download_gb).sum::<f64>() * 10.0).round() / 10.0
    }
}

/// The engine option for a file. Only these are ever passed to the engine.
fn flag(part: &str) -> Option<&'static str> {
    match part {
        "model" => Some("--model"),
        "diffusion-model" => Some("--diffusion-model"),
        "vae" => Some("--vae"),
        "llm" => Some("--llm"),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Catalog {
    models: Vec<ImageModel>,
}

pub fn catalog() -> Vec<ImageModel> {
    let c: Catalog = serde_json::from_str(include_str!("../resources/image_models.json")).expect("built-in image_models.json is valid");
    c.models
}

pub fn find(id: &str) -> Option<ImageModel> {
    catalog().into_iter().find(|m| m.id == id)
}

/// `models/images/<id>/`: one folder per image model.
fn dir(paths: &Paths, id: &str) -> PathBuf {
    paths.models().join("images").join(id)
}

/// Where a file of the model is kept: `<part>.gguf` or `<part>.safetensors`.
fn part_path(paths: &Paths, id: &str, p: &Part) -> PathBuf {
    let ext = if p.file.to_ascii_lowercase().ends_with(".safetensors") { "safetensors" } else { "gguf" };
    dir(paths, id).join(format!("{}.{ext}", p.part))
}

pub fn is_installed(paths: &Paths, m: &ImageModel) -> bool {
    m.files.iter().all(|p| part_path(paths, &m.id, p).exists())
}

/// Bytes already downloaded of unfinished downloads (they resume from there).
pub fn partial_bytes(paths: &Paths, m: &ImageModel) -> u64 {
    m.files
        .iter()
        .map(|p| {
            let path = part_path(paths, &m.id, p);
            let part = path.with_extension(format!("{}.part", path.extension().unwrap_or_default().to_string_lossy()));
            std::fs::metadata(part).map_or(0, |m| m.len())
        })
        .sum()
}

/// The best-scoring image model that fits comfortably.
pub fn recommend(hw: &Hardware, build: Option<&Build>) -> Option<String> {
    let gpu = uses_gpu(hw, build);
    catalog()
        .into_iter()
        .map(|m| (if gpu { m.gpu_score } else { m.cpu_score }, m))
        .filter(|(score, m)| *score > 0 && fit(m.need_for(hw, build), hw, build).0 == Fit::Good)
        .max_by_key(|(score, _)| *score)
        .map(|(_, m)| m.id)
}

pub async fn download(app: &AppHandle, http: &reqwest::Client, paths: &Paths, m: &ImageModel, cancel: Arc<AtomicBool>) -> Result<()> {
    let task = format!("image-model:{}", m.id);
    std::fs::create_dir_all(dir(paths, &m.id))?;
    let total = m.files.len();
    for (i, p) in m.files.iter().enumerate() {
        let dest = part_path(paths, &m.id, p);
        if dest.exists() {
            continue;
        }
        if p.revision.len() != 40 || !p.revision.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("{} is not pinned to a repository version", p.file);
        }
        let url = format!("https://huggingface.co/{}/resolve/{}/{}", p.repo, p.revision, p.file);
        let stage = format!("Downloading part {} of {total}", i + 1);
        download::download(app, http, &url, &dest, &task, &stage, Some(&p.sha256), cancel.clone()).await?;
    }
    Ok(())
}

pub fn delete(paths: &Paths, id: &str) -> Result<()> {
    let d = dir(paths, id);
    if d.exists() {
        std::fs::remove_dir_all(&d).with_context(|| format!("cannot delete {}", d.display()))?;
    }
    Ok(())
}

/// Removes work folders left by an image that was being made when Lychnos closed.
pub fn clear_work(paths: &Paths) {
    let Ok(entries) = std::fs::read_dir(paths.folder("images")) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        // Only real folders named by Lychnos (never following a link).
        if name.starts_with("work-") && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn uses_gpu(hw: &Hardware, build: Option<&Build>) -> bool {
    build.is_some_and(|b| b.uses_gpu) && hw.best_gpu().is_some()
}

/// How an image will be made, decided just before starting, from the memory free right now.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub size: (u32, u32),
    /// Part of the model stays in normal memory (a graphics card with too little memory of its own).
    pub offload: bool,
    /// Cap on the engine's own working memory (bytes): it is stopped rather than crowd out the PC.
    pub memory_limit: u64,
    /// Told to the user when the image is made smaller than usual.
    pub note: Option<String>,
}

/// Like the chat model's memory check (context.rs): refuses, rather than letting the PC run out of
/// memory, when the image model doesn't fit the memory free now (after a reserve for Windows). Uses
/// the smaller size when only that fits.
pub fn plan(m: &ImageModel, hw: &Hardware, build: Option<&Build>, available_ram_gb: f64, shape: &str) -> Result<Plan> {
    let budget = crate::context::live_budget_gb(hw, build, available_ram_gb);
    let gpu = uses_gpu(hw, build);
    let options: &[(u32, f64)] = if gpu { &[(m.side[0], m.need_gb[0]), (m.side[1], m.need_gb[1])] } else { &[(m.side[1], m.need_gb[1])] };
    let Some(&(side, need)) = options.iter().find(|(_, need)| *need <= budget) else {
        let least = options.last().map_or(0.0, |o| o.1);
        bail!(
            "Not enough free memory to create an image safely: {} needs about {least:.0} GB, and about {budget:.1} GB is \
             free after keeping a reserve for Windows. Close other programs, or choose a smaller image model in Setup.",
            m.name
        );
    };
    let note = (gpu && side < m.side[0]).then(|| "made smaller than usual to fit the free memory".to_string());
    let offload = matches!(build.filter(|b| b.uses_gpu).and_then(|_| hw.best_gpu()), Some(g) if !g.integrated && need > g.vram_gb * 0.95);
    // The cap covers the engine's own (system) memory, not the graphics card's: free RAM minus the
    // same reserve for Windows as above.
    let ram_free = available_ram_gb - (hw.ram_gb * 0.1).max(2.0);
    // With the model split between the graphics card and normal memory, the engine keeps all of the
    // model's files in normal memory: they must fit there too (under the cap), or it would only fail
    // after loading for a while.
    let weights = m.download_gb() + 1.0;
    if offload && weights > ram_free {
        bail!(
            "Not enough free memory to create an image safely: the graphics card has too little memory of its own for {}, \
             so its files (about {weights:.0} GB) must also fit in the PC's normal memory, and about {:.1} GB is free after \
             keeping a reserve for Windows. Close other programs, or choose a smaller image model in Setup.",
            m.name,
            ram_free.max(0.0)
        );
    }
    let ram_free = ram_free.max(1.0);
    Ok(Plan { size: size_for(side, shape), offload, memory_limit: (ram_free * 1024.0 * 1024.0 * 1024.0) as u64, note })
}

/// Removes `<lora:name:weight>` tags: in the description they would make the engine look for and
/// load extra model files by name (descriptions copied from prompt-sharing sites often contain them).
/// Only the model files Lychnos chose are ever loaded.
pub fn without_engine_tags(prompt: &str) -> String {
    static TAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)<\s*lora\s*:[^>]*>").unwrap());
    let mut s = prompt.to_string();
    // Repeated, because removing an inner tag can join the text around it into a new one.
    while TAG.is_match(&s) {
        s = TAG.replace_all(&s, "").into_owned();
    }
    s.trim().to_string()
}

/// Image shapes offered in the chat.
pub fn size_for(long: u32, shape: &str) -> (u32, u32) {
    // Sizes must be multiples of 64; the short side is 3/4 of the long one.
    let short = (long * 3 / 4) / 64 * 64;
    match shape {
        "wide" => (long, short),
        "tall" => (short, long),
        _ => (long, long),
    }
}

/// Progress of the image being made.
pub enum Progress {
    Loading,
    Step(u32, u32),
    Finishing,
}

/// Runs the engine and returns the PNG it wrote (in `work`).
#[allow(clippy::too_many_arguments)]
pub async fn generate(
    paths: &Paths,
    engine: &Installed,
    m: &ImageModel,
    prompt: &str,
    plan: &Plan,
    work: &Path,
    on_progress: impl Fn(Progress),
    cancel: Arc<AtomicBool>,
) -> Result<PathBuf> {
    let (width, height) = plan.size;
    std::fs::create_dir_all(work)?;
    let prompt_file = work.join("prompt.txt");
    std::fs::write(&prompt_file, without_engine_tags(prompt))?;
    let out = work.join("image.png");

    let mut cmd = tokio::process::Command::new(engine.server_exe());
    // stable-diffusion.cpp and ggml read settings from SD_* / GGML_* environment variables; settings
    // made on this PC for other uses must not change how Lychnos runs it.
    for (k, _) in std::env::vars_os() {
        let u = k.to_string_lossy().to_ascii_uppercase();
        if u.starts_with("SD_") || u.starts_with("GGML_") || u.starts_with("LLAMA_") {
            cmd.env_remove(&k);
        }
    }
    for p in &m.files {
        let f = flag(&p.part).ok_or_else(|| anyhow!("unknown model part '{}'", p.part))?;
        let path = part_path(paths, &m.id, p);
        if crate::paths::is_link(&path) {
            bail!("a file of this image model is a link; delete the model in Setup and download it again");
        }
        cmd.arg(f).arg(path);
    }
    cmd.arg("--prompt-file").arg(&prompt_file)
        .arg("--output").arg(&out)
        .args(["--steps", &m.steps.to_string()])
        .args(["--cfg-scale", &m.cfg_scale.to_string()])
        .args(["--width", &width.to_string(), "--height", &height.to_string()])
        .args(["--seed", "-1"]) // a new image every time
        // Extra model files (LoRA) are never loaded: tags asking for them are removed from the
        // description, and the engine's LoRA folder is the empty work folder.
        .arg("--lora-model-dir").arg(work)
        // Likewise for SD 1.x "embeddings" (looked up by words of the description).
        .arg("--embd-dir").arg(work);
    if let Some(s) = &m.sampler {
        cmd.args(["--sampling-method", s]);
    }
    if plan.offload {
        cmd.arg("--offload-to-cpu");
    }
    let log_path = paths.logs().join(if crate::paths::is_preview() { "image-engine-preview.log" } else { "image-engine.log" });
    let mut log = std::fs::File::create(&log_path).context("cannot create the image engine log")?;
    cmd.current_dir(&engine.bin_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // no console window
    let mut child = cmd.spawn().context("cannot start the image engine")?;
    // Its own Windows job: caps its memory, and ends it whenever this job handle closes (Stop, an
    // error, or Lychnos closing or crashing). Without the cap it is not run at all.
    #[cfg(windows)]
    let _job = match child.raw_handle().map(|h| Job::limit(h, plan.memory_limit)) {
        Some(Ok(job)) => job,
        _ => {
            let _ = child.kill().await;
            bail!("Lychnos couldn't limit the image engine's memory on this PC, so it was not run");
        }
    };

    on_progress(Progress::Loading);
    let mut stdout = child.stdout.take().context("no output from the image engine")?;
    let mut stderr = child.stderr.take().context("no output from the image engine")?;
    let (mut buf_out, mut buf_err) = ([0u8; 4096], [0u8; 4096]);
    let (mut out_open, mut err_open) = (true, true);
    let mut tracker = Tracker::default();
    let mut handle = |bytes: &[u8]| {
        use std::io::Write;
        let _ = log.write_all(bytes);
        for p in tracker.feed(&String::from_utf8_lossy(bytes)) {
            on_progress(p);
        }
    };
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill().await;
            bail!(download::Cancelled);
        }
        tokio::select! {
            n = stdout.read(&mut buf_out), if out_open => match n {
                Ok(0) | Err(_) => out_open = false,
                Ok(n) => handle(&buf_out[..n]),
            },
            n = stderr.read(&mut buf_err), if err_open => match n {
                Ok(0) | Err(_) => err_open = false,
                Ok(n) => handle(&buf_err[..n]),
            },
            s = child.wait(), if !out_open && !err_open => break s?,
            _ = tokio::time::sleep(Duration::from_millis(300)) => {}
        }
    };
    if !status.success() || !out.exists() {
        bail!(
            "the image engine stopped without an image ({status}). It may have needed more memory than is free: try a \
             smaller shape, close other programs, or use a smaller image model. {}",
            crate::server::log_tail(&log_path)
        );
    }
    Ok(out)
}

/// A Windows job for one run of the image engine (see `generate`). Kept as an integer so the
/// future that holds it can move between threads.
#[cfg(windows)]
struct Job(usize);

#[cfg(windows)]
impl Job {
    fn limit(process: std::os::windows::io::RawHandle, memory: u64) -> windows::core::Result<Job> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        };
        unsafe {
            let job = Job(CreateJobObjectW(None, PCWSTR::null())?.0 as usize);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.ProcessMemoryLimit = memory as usize;
            SetInformationJobObject(
                HANDLE(job.0 as *mut _),
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            AssignProcessToJobObject(HANDLE(job.0 as *mut _), HANDLE(process as *mut _))?;
            Ok(job)
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // Closing the last handle ends the engine if it is still running.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(self.0 as *mut _));
        }
    }
}

/// Reads the engine's output for progress. Output can come on either stream, in any chunks. Steps
/// are only counted between "sampling started" and "sample completed": loading the model shows
/// progress bars of the same form ("| 338/386 - ..."). Step bars look like "|=====>   | 3/8 - 2.51s/it".
#[derive(Default)]
struct Tracker {
    sampling: bool,
    done: bool,
    /// Number of steps, from "sampling started: ..., steps=8" (0 until known).
    total: u32,
    last: (u32, u32),
    /// The end of the previous piece of output, so a marker split between two reads is still found.
    tail: String,
}

static STEPS_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"steps=(\d+)").expect("valid regex"));
static BAR_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(\d+)/(\d+) - ").expect("valid regex"));

impl Tracker {
    fn feed(&mut self, piece: &str) -> Vec<Progress> {
        let mut out = Vec::new();
        let joined = format!("{}{piece}", self.tail);
        let keep = joined.char_indices().rev().nth(63).map_or(0, |(i, _)| i);
        self.tail = joined[keep..].to_string();
        let mut text = joined.as_str();
        if !self.sampling {
            let Some(i) = text.find("sampling started") else { return out };
            self.sampling = true;
            text = &text[i..];
        }
        if self.total == 0 {
            // Only trusted once something follows the number (a read may end in the middle of it).
            if let Some(c) = STEPS_RE.captures(text).filter(|c| c.get(0).is_some_and(|m| m.end() < text.len())) {
                self.total = c[1].parse().unwrap_or(0);
            }
        }
        if self.done {
            return out;
        }
        let end = text.find("sample completed");
        let steps = &text[..end.unwrap_or(text.len())];
        if let Some(c) = BAR_RE.captures_iter(steps).last() {
            let (n, t) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
            // Only the image's steps: the model also loads after sampling starts, with bars of the same form.
            if t > 0 && (self.total == 0 || t == self.total) && (n, t) != self.last {
                self.last = (n, t);
                out.push(Progress::Step(n, t));
            }
        }
        if end.is_some() {
            self.done = true;
            out.push(Progress::Finishing);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_check_before_creating() {
        use crate::hardware::{Gpu, Vendor};
        let z = find("z-image-turbo").unwrap();
        let gpu = |vram: f64, integrated: bool| Gpu { name: "g".into(), vendor: Vendor::Intel, vram_gb: vram, integrated };
        let pc = |ram: f64, g: Option<Gpu>| Hardware { cpu_name: "x".into(), cpu_cores: 8, ram_gb: ram, avx2: true, gpus: g.into_iter().collect() };
        let vulkan = crate::engine::find("sd-vulkan");
        let cpu = crate::engine::find("sd-cpu");
        // Built-in GPU, plenty free: full size.
        let p = plan(&z, &pc(64.0, Some(gpu(0.5, true))), vulkan, 40.0, "square").unwrap();
        assert_eq!((p.size, p.offload, p.note.is_none()), ((1024, 1024), false, true));
        // Built-in GPU, only enough for the small size: smaller, and the user is told.
        let p = plan(&z, &pc(32.0, Some(gpu(0.5, true))), vulkan, 12.0, "wide").unwrap();
        assert_eq!(p.size, (512, 384));
        assert!(p.note.is_some());
        // Not enough for anything: refused.
        assert!(plan(&z, &pc(16.0, None), cpu, 6.0, "square").is_err());
        // Graphics card with too little memory of its own: part of the model stays in normal memory.
        let p = plan(&z, &pc(32.0, Some(gpu(8.0, false))), vulkan, 20.0, "square").unwrap();
        assert!(p.offload);
        assert_eq!(p.size, (1024, 1024));
        // The cap never exceeds what was free (minus the reserve).
        assert!(p.memory_limit < 20 * 1024 * 1024 * 1024);
        // Graphics card too small, and the model's files don't fit in the free normal memory: refused
        // up front (16 GB PC, 8 GB card, 8 GB free: the budget looks fine, but ~7.7 GB of files > 6 GB).
        assert!(plan(&z, &pc(16.0, Some(gpu(8.0, false))), vulkan, 8.0, "square").is_err());
    }

    #[test]
    fn extra_model_files_are_never_requested() {
        assert_eq!(without_engine_tags("a fox <lora:../../secret:1.0> in snow <LoRA : x:0.5>"), "a fox  in snow");
        assert_eq!(without_engine_tags("a <b>bold</b> fox"), "a <b>bold</b> fox");
        // Nested: removing the inner tag must not leave a working outer one.
        assert!(!without_engine_tags(r"a fox <lo<lora:x:1>ra:..\..\evil:1>").to_lowercase().contains("<lora"));
    }

    #[test]
    fn progress_counts_only_image_steps() {
        let mut t = Tracker::default();
        let steps = |v: Vec<Progress>| v.iter().map(|p| match p { Progress::Step(n, t) => format!("{n}/{t}"), Progress::Finishing => "done".into(), Progress::Loading => "loading".into() }).collect::<Vec<_>>().join(",");
        assert_eq!(steps(t.feed("loading tensors |=====> | 338/386 - 120.5it/s")), "");
        assert_eq!(steps(t.feed("[I] sampling started: method=euler, steps=8\n  |==>  | 1/8 - 15.56s/it")), "1/8");
        assert_eq!(steps(t.feed("\r  |====>  | 2/8 - 8.62s/it\r  |=====> | 3/8 - 8.60s/it")), "3/8");
        assert_eq!(steps(t.feed("loading tensors | 260/452 - 300it/s")), "");
        assert_eq!(steps(t.feed("| 8/8 - 8.69s/it\n[I] sample completed in 76.70 s")), "8/8,done");
        assert_eq!(steps(t.feed("decoding |==> | 5/9 - 1s/it")), "");
        // Markers split between two reads are still found.
        let mut t = Tracker::default();
        assert_eq!(steps(t.feed("[I] sampling sta")), "");
        assert_eq!(steps(t.feed("rted: method=euler, steps=4\n | 1/4 - 2s/it")), "1/4");
        assert_eq!(steps(t.feed(" | 4/4 - 2s/it [I] sample comp")), "4/4");
        assert_eq!(steps(t.feed("leted in 9 s")), "done");
        // The step count arriving later, or cut in half, is still read correctly.
        let mut t = Tracker::default();
        assert_eq!(steps(t.feed("[I] sampling started: method=euler, steps=1")), "");
        assert_eq!(steps(t.feed("6\n loading | 260/452 - 300it/s")), "");
        assert_eq!(steps(t.feed(" | 3/16 - 2s/it")), "3/16");
    }

    #[test]
    fn catalog_is_pinned_and_safe() {
        for m in catalog() {
            assert!(crate::models::valid_id(&m.id), "{}", m.id);
            assert!(!m.files.is_empty());
            for p in &m.files {
                assert!(flag(&p.part).is_some(), "{}: {}", m.id, p.part);
                assert_eq!(p.revision.len(), 40, "{}", p.file);
                assert_eq!(p.sha256.len(), 64, "{}", p.file);
            }
            for side in m.side {
                let (w, h) = size_for(side, "wide");
                assert!(w % 64 == 0 && h % 64 == 0 && w > h);
            }
            assert!(m.need_gb[0] >= m.need_gb[1]);
        }
    }
}
