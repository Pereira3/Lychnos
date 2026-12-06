//! The model catalog: what can be downloaded, what fits this PC, and downloading.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::download;
use crate::engine::Build;
use crate::hardware::Hardware;
use crate::paths::Paths;

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub repo: String,
    #[serde(default)]
    pub quant: Option<String>,
    #[serde(alias = "download_gb")]
    pub download_gb: f64,
    #[serde(alias = "need_gb")]
    pub need_gb: f64,
    #[serde(alias = "gpu_score")]
    pub gpu_score: u32,
    #[serde(alias = "cpu_score")]
    pub cpu_score: u32,
    /// Preference for the "Reading images" role, [with a GPU, CPU only]; absent = never recommended.
    #[serde(default, alias = "vision_score", skip_serializing_if = "Option::is_none")]
    pub vision_score: Option<[u32; 2]>,
    /// Preference for the "Coding" role, [with a GPU, CPU only]; absent = never recommended.
    #[serde(default, alias = "coding_score", skip_serializing_if = "Option::is_none")]
    pub coding_score: Option<[u32; 2]>,
    #[serde(default)]
    pub notes: String,
    /// The model's own license (e.g. "Apache-2.0", "Gemma Terms of Use"), shown in Setup.
    #[serde(default)]
    pub license: String,
    /// Exact file in the repository. Built-in models and models added by the user are pinned to a
    /// file, a repository version (`revision`) and its SHA-256, so a swapped file is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Repository version (commit) the file is downloaded from; "main" if unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// SHA-256 published by Hugging Face for `file`, checked after downloading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Added by the user from a Hugging Face link, not part of the built-in list.
    #[serde(default)]
    pub custom: bool,
    /// For models that can see images: the vision add-on ("multimodal projector") in the same
    /// repository and version, pinned by SHA-256 like the model itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj: Option<Projector>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Projector {
    pub file: String,
    pub sha256: String,
    #[serde(alias = "download_gb")]
    pub download_gb: f64,
}

#[derive(Deserialize)]
struct Catalog {
    models: Vec<CatalogModel>,
}

/// The built-in list.
pub fn catalog() -> Vec<CatalogModel> {
    let c: Catalog = serde_json::from_str(include_str!("../resources/models.json"))
        .expect("built-in models.json is valid");
    c.models
}

/// Model IDs are also file names: lowercase letters, digits and dashes only.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 120 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Models the user added; each is described by `models/<id>.json` next to its `.gguf`.
/// A description whose ID is unsafe or doesn't match its file name is ignored.
pub fn custom(paths: &Paths) -> Vec<CatalogModel> {
    let Ok(entries) = std::fs::read_dir(paths.models()) else { return vec![] };
    let mut list: Vec<CatalogModel> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let m: CatalogModel = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            let stem = e.path().file_stem()?.to_string_lossy().to_string();
            (m.custom && valid_id(&m.id) && m.id == stem).then_some(m)
        })
        .collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

/// Built-in models followed by the user's own.
pub fn all(paths: &Paths) -> Vec<CatalogModel> {
    let mut list = catalog();
    list.extend(custom(paths));
    list
}

pub fn find(paths: &Paths, id: &str) -> Option<CatalogModel> {
    all(paths).into_iter().find(|m| m.id == id)
}

fn sidecar(paths: &Paths, id: &str) -> PathBuf {
    paths.models().join(format!("{id}.json"))
}

pub fn save_custom(paths: &Paths, m: &CatalogModel) -> Result<()> {
    std::fs::create_dir_all(paths.models())?;
    crate::paths::write_atomic(&sidecar(paths, &m.id), serde_json::to_string_pretty(m)?.as_bytes())
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
    Good,
    Tight,
    TooBig,
}

/// How well a model of `need_gb` fits, given the hardware and the engine build in use.
pub fn fit(need_gb: f64, hw: &Hardware, build: Option<&Build>) -> (Fit, String) {
    let ram = hw.ram_gb;
    let gpu = build.filter(|b| b.uses_gpu).and_then(|_| hw.best_gpu());
    match gpu {
        Some(g) if !g.integrated => {
            if need_gb <= g.vram_gb * 0.95 {
                (Fit::Good, format!("Fits in the GPU's {} GB", g.vram_gb))
            } else if need_gb <= g.vram_gb + ram * 0.5 {
                (Fit::Tight, "Partly on the GPU, partly in RAM: works, but slower".into())
            } else {
                (Fit::TooBig, "Too big for this PC's memory".into())
            }
        }
        Some(_) => {
            // Integrated GPUs can use up to about half of system RAM.
            if need_gb <= ram * 0.5 {
                (Fit::Good, format!("Fits in the memory the built-in GPU can use (~{:.0} GB)", ram * 0.5))
            } else if need_gb <= ram * 0.7 {
                (Fit::Tight, "Fits, but leaves little memory for other programs".into())
            } else {
                (Fit::TooBig, "Too big for this PC's memory".into())
            }
        }
        None => {
            if need_gb <= ram * 0.6 {
                (Fit::Good, format!("Fits in {} GB of RAM", ram))
            } else if need_gb <= ram * 0.8 {
                (Fit::Tight, "Fits, but leaves little memory for other programs".into())
            } else {
                (Fit::TooBig, "Too big for this PC's memory".into())
            }
        }
    }
}

/// What a model is used for (model roles): each role has its own model and recommendation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Chat,
    Coding,
    Vision,
}

/// The best-scoring built-in model for a role that fits comfortably.
pub fn recommend(role: Role, hw: &Hardware, build: Option<&Build>) -> Option<String> {
    let gpu = build.is_some_and(|b| b.uses_gpu) && hw.best_gpu().is_some();
    catalog()
        .into_iter()
        .map(|m| {
            let pair = match role {
                Role::Chat => [m.gpu_score, m.cpu_score],
                Role::Coding => m.coding_score.unwrap_or_default(),
                Role::Vision => m.vision_score.unwrap_or_default(),
            };
            (if gpu { pair[0] } else { pair[1] }, m)
        })
        .filter(|(score, m)| *score > 0 && fit(m.need_gb, hw, build).0 == Fit::Good)
        .max_by_key(|(score, _)| *score)
        .map(|(_, m)| m.id)
}

pub fn file_path(paths: &Paths, id: &str) -> PathBuf {
    paths.models().join(format!("{id}.gguf"))
}

pub fn is_installed(paths: &Paths, id: &str) -> bool {
    file_path(paths, id).exists()
}

/// Where the model's vision add-on is kept (IDs contain no dots, so this never clashes with a model).
pub fn mmproj_path(paths: &Paths, id: &str) -> PathBuf {
    paths.models().join(format!("{id}.mmproj.gguf"))
}

/// The model can see images on this PC: it has a vision add-on and it is downloaded.
pub fn has_vision(paths: &Paths, m: &CatalogModel) -> bool {
    m.mmproj.is_some() && mmproj_path(paths, &m.id).exists()
}

/// Files to check with "Verify": the model and, when downloaded, its vision add-on, with their
/// pinned fingerprints.
pub fn pinned_files(paths: &Paths, m: &CatalogModel) -> Vec<(PathBuf, Option<String>)> {
    let mut v = vec![(file_path(paths, &m.id), m.sha256.clone())];
    if let Some(p) = &m.mmproj {
        let path = mmproj_path(paths, &m.id);
        if path.exists() {
            v.push((path, Some(p.sha256.clone())));
        }
    }
    v
}

/// Bytes already downloaded of an unfinished download (it resumes from there).
pub fn partial_bytes(paths: &Paths, id: &str) -> u64 {
    std::fs::metadata(paths.models().join(format!("{id}.gguf.part")))
        .map(|m| m.len())
        .unwrap_or(0)
}

/// Deletes the model's file (and, for a model the user added, its description, so it leaves the list).
pub fn delete(paths: &Paths, id: &str) -> Result<()> {
    let extra = [mmproj_path(paths, id), paths.models().join(format!("{id}.mmproj.gguf.part"))];
    for p in [file_path(paths, id), paths.models().join(format!("{id}.gguf.part")), sidecar(paths, id)].into_iter().chain(extra) {
        if p.exists() {
            std::fs::remove_file(&p).with_context(|| format!("cannot delete {}", p.display()))?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct RepoFile {
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
    /// Large files are stored with Git LFS; `lfs.oid` is the file's SHA-256.
    #[serde(default)]
    pub lfs: Option<Lfs>,
}

#[derive(Deserialize)]
pub(crate) struct Lfs {
    pub oid: String,
    #[serde(default)]
    pub size: u64,
}

impl RepoFile {
    pub fn sha256(&self) -> Option<String> {
        self.lfs.as_ref().map(|l| l.oid.clone()).filter(|h| h.len() == 64)
    }
    pub fn bytes(&self) -> u64 {
        self.lfs.as_ref().map(|l| l.size).filter(|s| *s > 0).unwrap_or(self.size)
    }
}

/// Finds the .gguf file for this model's quantization in its Hugging Face repository.
/// Returns its download URL and the SHA-256 Hugging Face publishes for it.
async fn resolve_url(http: &reqwest::Client, m: &CatalogModel) -> Result<(String, Option<String>)> {
    let files: Vec<RepoFile> = http
        .get(format!("https://huggingface.co/api/models/{}/tree/main", m.repo))
        .send()
        .await
        .context("cannot reach Hugging Face")?
        .error_for_status()
        .with_context(|| format!("Hugging Face repository {} not found", m.repo))?
        .json()
        .await?;
    let ggufs: Vec<&RepoFile> = files
        .iter()
        .filter(|f| f.kind == "file")
        .filter(|f| {
            let p = f.path.to_lowercase();
            p.ends_with(".gguf") && !p.starts_with("mmproj")
        })
        .collect();
    let chosen = match &m.quant {
        Some(q) => {
            let q = q.to_lowercase();
            ggufs.iter().find(|f| {
                let p = f.path.to_lowercase();
                p.ends_with(&format!("-{q}.gguf")) || p.ends_with(&format!(".{q}.gguf"))
            })
        }
        None if ggufs.len() == 1 => ggufs.first(),
        None => None,
    }
    .ok_or_else(|| anyhow!("no matching .gguf file in {}", m.repo))?;
    Ok((format!("https://huggingface.co/{}/resolve/main/{}", m.repo, chosen.path), chosen.sha256()))
}

pub async fn download(
    app: &AppHandle,
    http: &reqwest::Client,
    paths: &Paths,
    id: &str,
    cancel: Arc<AtomicBool>,
) -> Result<()> {
    let m = find(paths, id).ok_or_else(|| anyhow!("unknown model '{id}'"))?;
    let task = format!("model:{id}");
    // Already downloaded (e.g. only the vision add-on is missing): keep it.
    if !is_installed(paths, id) {
        download_model_file(app, http, paths, &m, &task, cancel.clone()).await?;
    }
    if let Some(p) = &m.mmproj {
        let dest = mmproj_path(paths, id);
        if !dest.exists() {
            let rev = pinned_revision(&m).ok_or_else(|| anyhow!("the vision add-on is not pinned to a version"))?;
            let url = format!("https://huggingface.co/{}/resolve/{rev}/{}", m.repo, p.file);
            download::download(app, http, &url, &dest, &task, "Downloading image support", Some(&p.sha256), cancel).await?;
            let mut magic = [0u8; 4];
            let ok = std::fs::File::open(&dest).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic)).is_ok();
            if !ok || &magic != b"GGUF" {
                let _ = std::fs::remove_file(&dest);
                bail!("the downloaded vision add-on is not a usable file; it was deleted");
            }
        }
    }
    Ok(())
}

/// The repository version a model is pinned to, if it is a valid commit id.
fn pinned_revision(m: &CatalogModel) -> Option<&str> {
    m.revision.as_deref().filter(|r| r.len() == 40 && r.chars().all(|c| c.is_ascii_hexdigit()))
}

async fn download_model_file(
    app: &AppHandle,
    http: &reqwest::Client,
    paths: &Paths,
    m: &CatalogModel,
    task: &str,
    cancel: Arc<AtomicBool>,
) -> Result<()> {
    let id = m.id.as_str();
    download::emit(app, task, "Finding the file", 0, 0);
    let (url, sha256) = match &m.file {
        // Pinned: the exact file, version and fingerprint are in the catalog (built-in models) or
        // were recorded when the user added the model.
        Some(f) => {
            let rev = pinned_revision(m).unwrap_or("main");
            (format!("https://huggingface.co/{}/resolve/{rev}/{}", m.repo, f), m.sha256.clone())
        }
        None => resolve_url(http, m).await?,
    };
    // Never use a file that can't be verified.
    let sha256 = sha256.ok_or_else(|| {
        anyhow!("Hugging Face publishes no fingerprint for this file, so it can't be verified; it was not downloaded")
    })?;
    let dest = file_path(paths, id);
    download::download(app, http, &url, &dest, task, "Downloading", Some(&sha256), cancel).await?;

    // Make sure it really is a model file the engine can read (not, say, an error page).
    let check = dest.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || crate::gguf::read(&check)).await? {
        let _ = std::fs::remove_file(&dest);
        return Err(anyhow!("the downloaded file is not a usable model ({e:#}); it was deleted"));
    }
    Ok(())
}
