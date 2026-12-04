mod chats;
mod context;
mod download;
mod engine;
mod gguf;
mod hardware;
mod hf;
mod models;
mod paths;
mod server;
mod settings;
mod untrusted;
mod web;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, RunEvent, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

use hardware::Hardware;
use paths::Paths;
use server::{Phase, Server, StartArgs};
use settings::Settings;

type Res<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

pub struct AppState {
    paths: RwLock<Option<Paths>>,
    settings: Mutex<Settings>,
    hardware: Hardware,
    server: Server,
    http: reqwest::Client,
    /// Running downloads/installs by task id, with their cancel flag.
    tasks: Mutex<HashMap<String, Arc<AtomicBool>>>,
    generation: Mutex<Option<Arc<AtomicBool>>>,
    /// The last folder the user chose in the folder dialog (set_root only accepts that or the default).
    picked_folder: Mutex<Option<PathBuf>>,
}

impl AppState {
    fn paths(&self) -> Res<Paths> {
        self.paths.read().unwrap().clone().ok_or_else(|| "Choose a data folder first.".into())
    }
    fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }
    fn update_settings(&self, f: impl FnOnce(&mut Settings)) -> Res<()> {
        let paths = self.paths()?;
        let mut s = self.settings.lock().unwrap();
        f(&mut s);
        if paths::is_preview() {
            return Ok(()); // preview: changes last only for this window, the real settings stay untouched
        }
        s.save(&paths).map_err(err)
    }
    fn begin_task(&self, task: &str) -> Res<Arc<AtomicBool>> {
        let mut tasks = self.tasks.lock().unwrap();
        if tasks.contains_key(task) {
            return Err("Already in progress.".into());
        }
        let flag = Arc::new(AtomicBool::new(false));
        tasks.insert(task.into(), flag.clone());
        Ok(flag)
    }
    fn end_task(&self, task: &str) {
        self.tasks.lock().unwrap().remove(task);
    }
    fn is_running(&self, task: &str) -> bool {
        self.tasks.lock().unwrap().contains_key(task)
    }
}

// ------------------------------------------------------------------ data folder

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    root: Option<String>,
    default_root: String,
    version: String,
    /// Started with --first-run-preview.
    preview: bool,
}

#[tauri::command]
fn bootstrap(app: AppHandle, state: State<AppState>) -> Bootstrap {
    Bootstrap {
        root: state.paths.read().unwrap().as_ref().map(|p| p.root.display().to_string()),
        default_root: paths::default_root().display().to_string(),
        version: app.package_info().version.to_string(),
        preview: paths::is_preview(),
    }
}

#[tauri::command]
async fn pick_folder(app: AppHandle, state: State<'_, AppState>) -> Res<Option<String>> {
    let picked = app.dialog().file().blocking_pick_folder().and_then(|p| p.into_path().ok());
    *state.picked_folder.lock().unwrap() = picked.clone();
    Ok(picked.map(|p| p.display().to_string()))
}

fn activate_root(state: &AppState, root: PathBuf) -> anyhow::Result<()> {
    paths::check_root(&root)?;
    let p = Paths::new(root);
    p.ensure()?;
    paths::save_root(&p.root)?;
    // A preview window may run next to the normal app on the same data: never stop its engine.
    if !paths::is_preview() {
        server::kill_leftover(&p);
    }
    *state.settings.lock().unwrap() = Settings::load(&p);
    *state.paths.write().unwrap() = Some(p);
    Ok(())
}

#[tauri::command]
async fn set_root(app: AppHandle, state: State<'_, AppState>, path: String) -> Res<()> {
    // Only the default folder, or the LychnosData folder inside one the user just picked in the
    // folder dialog (never an arbitrary path, e.g. a network share).
    let wanted = PathBuf::from(&path);
    let picked = state.picked_folder.lock().unwrap().clone();
    let same = |a: &std::path::Path, b: &std::path::Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    let allowed = same(&wanted, &paths::default_root())
        || picked.as_ref().is_some_and(|p| same(&wanted, p) || same(&wanted, &p.join("LychnosData")));
    if !allowed {
        return Err("Choose the data folder with the Change… button.".into());
    }
    if let Ok(old) = state.paths() {
        state.server.stop(&app, &old).await;
    }
    activate_root(&state, PathBuf::from(path)).map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoveResult {
    /// The data folder still exists because it contains files Lychnos didn't create.
    folder_kept: Option<String>,
    /// Windows' uninstaller was opened (Lychnos closes right after).
    uninstaller_started: bool,
}

/// "Delete all data and uninstall": stops the AI, deletes everything Lychnos stored, then opens
/// the Windows uninstaller for the program and closes the app.
#[tauri::command]
async fn uninstall_everything(app: AppHandle, state: State<'_, AppState>) -> Res<RemoveResult> {
    if paths::is_preview() {
        return Err("Not available in first-run preview mode.".into());
    }
    if !native_confirm(&app, "Delete everything?", "Permanently delete ALL your Lychnos chats, downloaded models, AI engines and settings, then uninstall Lychnos? This cannot be undone.", "Delete everything") {
        return Err("Cancelled".into());
    }
    for flag in state.tasks.lock().unwrap().values() {
        flag.store(true, Ordering::Relaxed);
    }
    let paths = state.paths()?;
    state.server.stop(&app, &paths).await;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await; // let downloads and the engine release files

    let root_removed = paths::remove_all_data(&paths).map_err(err)?;
    paths::remove_config();
    *state.paths.write().unwrap() = None;

    let uninstaller = paths::program_dir().map(|d| d.join("uninstall.exe")).filter(|p| p.exists());
    let started = match uninstaller {
        // /DELETEAPPDATA: the uninstaller also removes the window's cache (WebView2 profile).
        Some(exe) => std::process::Command::new(exe).arg("/DELETEAPPDATA").spawn().is_ok(),
        None => false, // development build: nothing installed
    };
    if started {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            app2.exit(0);
        });
    }
    Ok(RemoveResult {
        folder_kept: (!root_removed).then(|| paths.root.display().to_string()),
        uninstaller_started: started,
    })
}

// ------------------------------------------------------------------ overview

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineView {
    build: engine::Build,
    installed: Option<engine::Installed>,
    busy: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelView {
    model: models::CatalogModel,
    installed: bool,
    partial_bytes: u64,
    busy: bool,
    fit: models::Fit,
    fit_note: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    hardware: Hardware,
    engine_recommendation: engine::Recommendation,
    engines: Vec<EngineView>,
    models: Vec<ModelView>,
    recommended_model: Option<String>,
    settings: Settings,
    status: server::Status,
}

#[tauri::command]
fn overview(state: State<AppState>) -> Res<Overview> {
    let paths = state.paths()?;
    let settings = state.settings();
    let hw = &state.hardware;
    let rec = engine::recommend(hw);
    let build = fit_build(&state);

    let engines = engine::BUILDS
        .iter()
        .map(|b| EngineView {
            build: b.clone(),
            installed: engine::installed(&paths, b.id),
            busy: state.is_running(&format!("engine:{}", b.id)),
        })
        .collect();
    let models = models::all(&paths)
        .into_iter()
        .map(|m| {
            let (fit, fit_note) = models::fit(m.need_gb, hw, build);
            ModelView {
                installed: models::is_installed(&paths, &m.id),
                partial_bytes: models::partial_bytes(&paths, &m.id),
                busy: state.is_running(&format!("model:{}", m.id)),
                fit,
                fit_note,
                model: m,
            }
        })
        .collect();
    Ok(Overview {
        hardware: hw.clone(),
        recommended_model: models::recommend(hw, build),
        engine_recommendation: rec,
        engines,
        models,
        settings,
        status: state.server.status(),
    })
}

/// The engine build used to judge whether models fit: the one in use, or the recommended one
/// before any is installed.
fn fit_build(state: &AppState) -> Option<&'static engine::Build> {
    let rec = engine::recommend(&state.hardware).build;
    engine::find(state.settings().engine.as_deref().unwrap_or(&rec))
}

// ------------------------------------------------------------------ custom models

/// Lists the GGUF files of a Hugging Face model link, with size and fit for this PC.
#[tauri::command]
async fn hf_lookup(state: State<'_, AppState>, link: String) -> Res<hf::Lookup> {
    let paths = state.paths()?;
    hf::lookup(&state.http, &link, &paths, &state.hardware, fit_build(&state)).await.map_err(err)
}

/// Adds one file of a Hugging Face model to the model list (the UI then downloads it).
/// The file details are fetched again here rather than trusted from the UI.
#[tauri::command]
async fn add_custom_model(state: State<'_, AppState>, repo: String, path: String) -> Res<String> {
    let paths = state.paths()?;
    let found = hf::lookup(&state.http, &repo, &paths, &state.hardware, fit_build(&state)).await.map_err(err)?;
    let file = found.files.iter().find(|f| f.path == path).ok_or("That file is no longer in the repository.")?;
    let model = hf::to_model(&found.repo, found.revision.as_deref(), found.license.as_deref(), file);
    models::save_custom(&paths, &model).map_err(err)?;
    Ok(model.id)
}

// ------------------------------------------------------------------ engines

async fn run_engine_install(app: &AppHandle, state: &AppState, id: &str) -> Res<engine::Installed> {
    let paths = state.paths()?;
    let task = format!("engine:{id}");
    let cancel = state.begin_task(&task)?;
    let result = engine::install(app, &state.http, &paths, id, cancel).await;
    state.end_task(&task);
    download::emit_end(app, &task, result.as_ref().err().map(|e| format!("{e:#}")));
    let info = result.map_err(err)?;
    if state.settings().engine.is_none() {
        state.update_settings(|s| s.engine = Some(id.into()))?;
    }
    Ok(info)
}

#[tauri::command]
async fn install_engine(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    run_engine_install(&app, &state, &id).await.map(|_| ())
}

/// Installs the recommended build; if it does not work on this PC, tries the fallbacks.
/// Returns the id of the build that was installed.
#[tauri::command]
async fn install_recommended_engine(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let rec = engine::recommend(&state.hardware);
    let mut errors = Vec::new();
    for id in std::iter::once(&rec.build).chain(rec.fallbacks.iter()) {
        match run_engine_install(&app, &state, id).await {
            Ok(_) => {
                state.update_settings(|s| s.engine = Some(id.clone()))?;
                return Ok(id.clone());
            }
            Err(e) if e == "Cancelled" => return Err(e),
            Err(e) => errors.push(format!("{}: {e}", engine::find(id).map_or(id.as_str(), |b| b.label))),
        }
    }
    Err(format!("No engine build worked on this PC. {}", errors.join(" / ")))
}

/// A Windows dialog for destructive actions. Shown by the app itself (not the web page), so even
/// a compromised page could not confirm it on the user's behalf.
fn native_confirm(app: &AppHandle, title: &str, text: &str, ok: &str) -> bool {
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};
    let mut dialog = app.dialog().message(text).title(title);
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.parent(&window); // in front of Lychnos, not hidden behind it
    }
    dialog
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(ok.to_string(), "Cancel".to_string()))
        .blocking_show()
}

/// The first-run preview may be pointed at the real data folder: it must never delete or change it.
fn not_in_preview() -> Res<()> {
    if paths::is_preview() { Err("Not available in the first-run preview (it never changes your real data).".into()) } else { Ok(()) }
}

/// IDs come from the UI: only accept known ones, so an ID can never be used as a path
/// (e.g. "....Documents") to read, run or delete files elsewhere.
fn known_engine(id: &str) -> Res<()> {
    engine::find(id).map(|_| ()).ok_or_else(|| "Unknown AI engine.".into())
}

fn known_model(paths: &Paths, id: &str) -> Res<()> {
    if models::valid_id(id) && models::find(paths, id).is_some() { Ok(()) } else { Err("Unknown model.".into()) }
}

#[tauri::command]
async fn remove_engine(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    not_in_preview()?;
    let paths = state.paths()?;
    known_engine(&id)?;
    if state.server.status().engine.as_deref() == Some(id.as_str()) {
        state.server.stop(&app, &paths).await;
    }
    engine::remove(&paths, &id).map_err(err)?;
    if state.settings().engine.as_deref() == Some(id.as_str()) {
        state.update_settings(|s| s.engine = None)?;
    }
    Ok(())
}

#[tauri::command]
async fn select_engine(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    let paths = state.paths()?;
    known_engine(&id)?;
    engine::installed(&paths, &id).ok_or("That engine is not installed.")?;
    state.update_settings(|s| s.engine = Some(id))?;
    restart_if_running(&app, &state).await
}

// ------------------------------------------------------------------ models

#[tauri::command]
async fn download_model(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    let paths = state.paths()?;
    known_model(&paths, &id)?;
    let task = format!("model:{id}");
    let cancel = state.begin_task(&task)?;
    let result = models::download(&app, &state.http, &paths, &id, cancel).await;
    state.end_task(&task);
    download::emit_end(&app, &task, result.as_ref().err().map(|e| format!("{e:#}")));
    result.map_err(err)?;
    if state.settings().model.is_none() {
        state.update_settings(|s| s.model = Some(id))?;
    }
    Ok(())
}

#[tauri::command]
fn cancel_task(state: State<AppState>, task: String) {
    if let Some(flag) = state.tasks.lock().unwrap().get(&task) {
        flag.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
async fn delete_model(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    not_in_preview()?;
    let paths = state.paths()?;
    known_model(&paths, &id)?;
    if state.server.status().model.as_deref() == Some(id.as_str()) {
        state.server.stop(&app, &paths).await;
    }
    models::delete(&paths, &id).map_err(err)?;
    if state.settings().model.as_deref() == Some(id.as_str()) {
        state.update_settings(|s| s.model = None)?;
    }
    Ok(())
}

#[tauri::command]
async fn select_model(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    let paths = state.paths()?;
    known_model(&paths, &id)?;
    if !models::is_installed(&paths, &id) {
        return Err("That model is not downloaded yet.".into());
    }
    state.update_settings(|s| s.model = Some(id))?;
    restart_if_running(&app, &state).await
}

// ------------------------------------------------------------------ engine process

async fn restart_if_running(app: &AppHandle, state: &AppState) -> Res<()> {
    if state.server.status().phase != Phase::Stopped {
        start(app, state).await?;
    }
    Ok(())
}

async fn start(app: &AppHandle, state: &AppState) -> Res<()> {
    let paths = state.paths()?;
    let s = state.settings();
    let engine_id = s.engine.ok_or("Install an AI engine first (Setup).")?;
    let engine = engine::installed(&paths, &engine_id).ok_or("The selected AI engine is not installed.")?;
    // Outside the user profile, only run engine files this user owns (never files another account
    // put there).
    if !paths::inside_user_profile(&paths.root) {
        for entry in std::fs::read_dir(&engine.bin_dir).map_err(|e| e.to_string())?.flatten() {
            paths::require_owned_by_me(&entry.path())
                .map_err(|_| format!("The AI engine's files in {} were changed by another Windows account. Remove the engine in Setup and install it again.", engine.bin_dir.display()))?;
        }
    }
    let model_id = s.model.ok_or("Download a model first (Setup).")?;
    if !models::is_installed(&paths, &model_id) {
        return Err("The selected model is not downloaded yet.".into());
    }
    let model_name = models::find(&paths, &model_id).map_or(model_id.clone(), |m| m.name);
    let model_path = models::file_path(&paths, &model_id);

    // Free the memory of a running engine first, so the free-memory check below is accurate.
    if state.server.status().phase != Phase::Stopped {
        state.server.stop(app, &paths).await;
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    }

    // Memory safeguard: pick a context that fits the memory free right now, or refuse to start.
    let build = engine::find(&engine_id);
    let chosen = gguf::read(&model_path).map_err(err).and_then(|info| {
        context::choose_for_start(&info, s.ctx_size, &state.hardware, build, hardware::available_ram_gb()).map_err(err)
    });
    let (ctx_size, note) = match chosen {
        Ok(c) => c,
        Err(e) => {
            state.server.report_error(app, &e, &model_id, &engine_id);
            return Err(e);
        }
    };

    let args = StartArgs { engine, model_path, model_id, model_name, ctx_size, note };
    state.server.start(app, &state.http, &paths, args).await.map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContextChoices {
    /// The saved choice (0 = Auto).
    selected: u32,
    /// What Auto resolves to for this model on this PC.
    auto: u32,
    /// The model's trained maximum.
    model_max: u32,
    model_name: Option<String>,
    options: Vec<context::CtxOption>,
}

/// Context sizes for Settings, each with its memory estimate for the selected model.
#[tauri::command]
async fn context_options(state: State<'_, AppState>) -> Res<ContextChoices> {
    let paths = state.paths()?;
    let s = state.settings();
    let build = s.engine.as_deref().and_then(engine::find);
    let model = s.model.filter(|m| models::is_installed(&paths, m));
    let info = match &model {
        Some(m) => {
            let p = models::file_path(&paths, m);
            Some(tokio::task::spawn_blocking(move || gguf::read(&p)).await.map_err(|e| e.to_string())?.map_err(err)?)
        }
        None => None,
    };
    Ok(match info {
        Some(info) => ContextChoices {
            selected: s.ctx_size,
            auto: context::auto_ctx(&info, &state.hardware, build),
            model_max: context::max_ctx(&info),
            model_name: model.and_then(|m| models::find(&paths, &m)).map(|m| m.name),
            options: context::options(&info, &state.hardware, build),
        },
        None => ContextChoices { selected: s.ctx_size, auto: 0, model_max: 0, model_name: None, options: vec![] },
    })
}

#[tauri::command]
async fn start_engine(app: AppHandle, state: State<'_, AppState>) -> Res<()> {
    start(&app, &state).await
}

#[tauri::command]
async fn stop_engine(app: AppHandle, state: State<'_, AppState>) -> Res<()> {
    let paths = state.paths()?;
    state.server.stop(&app, &paths).await;
    Ok(())
}

#[tauri::command]
fn engine_status(state: State<AppState>) -> server::Status {
    state.server.status()
}

// ------------------------------------------------------------------ chats

#[tauri::command]
fn list_chats(state: State<AppState>) -> Res<Vec<chats::ChatSummary>> {
    Ok(chats::list(&state.paths()?))
}

#[tauri::command]
fn get_chat(state: State<AppState>, id: String) -> Res<chats::Chat> {
    chats::load(&state.paths()?, &id).map_err(err)
}

#[tauri::command]
fn delete_chat(state: State<AppState>, id: String) -> Res<()> {
    not_in_preview()?;
    chats::delete(&state.paths()?, &id).map_err(err)
}

#[tauri::command]
fn rename_chat(state: State<AppState>, id: String, title: String) -> Res<()> {
    not_in_preview()?;
    chats::rename(&state.paths()?, &id, &title).map_err(err)
}

#[tauri::command]
fn export_chat(app: AppHandle, state: State<AppState>, id: String) -> Res<String> {
    let path = chats::export_markdown(&state.paths()?, &id).map_err(err)?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

#[tauri::command]
async fn send_message(
    state: State<'_, AppState>,
    chat_id: Option<String>,
    text: String,
    on_event: Channel<chats::ChatEvent>,
) -> Res<String> {
    let paths = state.paths()?;
    let (api, key) = state.server.api().ok_or("The AI is not ready yet.")?;
    let model = state.server.status().model.unwrap_or_default();
    let settings = state.settings();
    let cancel = Arc::new(AtomicBool::new(false));
    *state.generation.lock().unwrap() = Some(cancel.clone());
    let result = chats::send(&paths, &state.http, &settings, &api, &key, &model, chat_id, text, &on_event, cancel).await;
    *state.generation.lock().unwrap() = None;
    if let Err(e) = &result {
        let _ = on_event.send(chats::ChatEvent::Error { message: format!("{e:#}") });
    }
    result.map_err(err)
}

#[tauri::command]
fn stop_generation(state: State<AppState>) {
    if let Some(flag) = state.generation.lock().unwrap().as_ref() {
        flag.store(true, Ordering::Relaxed);
    }
}

// ------------------------------------------------------------------ folders & settings

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FolderInfo {
    key: String,
    label: String,
    path: String,
    bytes: u64,
}

#[tauri::command]
async fn folders(state: State<'_, AppState>) -> Res<Vec<FolderInfo>> {
    let paths = state.paths()?;
    tokio::task::spawn_blocking(move || {
        paths::FOLDERS
            .iter()
            .map(|(key, label)| {
                let p = paths.folder(key);
                FolderInfo { key: key.to_string(), label: label.to_string(), bytes: paths::dir_size(&p), path: p.display().to_string() }
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

fn folder_path(state: &AppState, key: &str) -> Res<PathBuf> {
    let paths = state.paths()?;
    if key == "root" {
        return Ok(paths.root);
    }
    paths::FOLDERS.iter().find(|(k, _)| *k == key).ok_or("Unknown folder.")?;
    Ok(paths.folder(key))
}

#[tauri::command]
fn open_folder(app: AppHandle, state: State<AppState>, key: String) -> Res<()> {
    let p = folder_path(&state, &key)?;
    app.opener().open_path(p.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
async fn clear_folder(app: AppHandle, state: State<'_, AppState>, key: String) -> Res<()> {
    not_in_preview()?;
    let p = folder_path(&state, &key)?;
    if key == "root" {
        return Err("Clear the folders one by one.".into());
    }
    if !state.tasks.lock().unwrap().is_empty() && (key == "models" || key == "engines") {
        return Err("Wait for the running downloads to finish (or cancel them) first.".into());
    }
    let label = paths::FOLDERS.iter().find(|(k, _)| *k == key).map_or(key.as_str(), |(_, l)| l);
    if !native_confirm(&app, "Delete all?", &format!("Permanently delete everything in {label}?"), "Delete") {
        return Err("Cancelled".into());
    }
    if key == "models" || key == "engines" || key == "logs" {
        state.server.stop(&app, &state.paths()?).await;
    }
    paths::clear_dir(&p).map_err(err)?;
    match key.as_str() {
        "models" => state.update_settings(|s| s.model = None)?,
        "engines" => state.update_settings(|s| s.engine = None)?,
        _ => {}
    }
    Ok(())
}

#[tauri::command]
fn save_preferences(state: State<AppState>, ctx_size: u32, auto_start: bool, check_updates: bool) -> Res<()> {
    // 0 = Auto. Explicit sizes are still checked against the model and free memory at start.
    let ctx = if ctx_size == 0 { 0 } else { ctx_size.clamp(context::MIN_CTX, 262_144) };
    state.update_settings(|s| {
        s.ctx_size = ctx;
        s.auto_start = auto_start;
        s.check_updates = check_updates;
    })
}

// ------------------------------------------------------------------ updates

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateInfo {
    current: String,
    /// The newer version, if there is one.
    available: Option<String>,
    notes: Option<String>,
}

/// Until the GitHub repository is filled in (tauri.conf.json → plugins.updater.endpoints),
/// updates are switched off instead of failing with a confusing network error.
fn updates_configured(app: &AppHandle) -> Res<()> {
    let ok = app.config().plugins.0.get("updater")
        .and_then(|u| u.get("endpoints"))
        .and_then(|e| e.as_array())
        .is_some_and(|a| !a.is_empty() && a.iter().all(|x| x.as_str().is_some_and(|s| !s.contains("OWNER/REPO"))));
    if ok { Ok(()) } else { Err("Updates are not set up in this build yet.".into()) }
}

/// Asks GitHub whether a newer release exists (only when the user asks, or at start-up if enabled).
#[tauri::command]
async fn check_update(app: AppHandle) -> Res<UpdateInfo> {
    updates_configured(&app)?;
    let current = app.package_info().version.to_string();
    let update = app.updater().map_err(|e| e.to_string())?
        .check().await
        .map_err(|e| format!("Could not check for updates: {e}"))?;
    Ok(UpdateInfo {
        current,
        available: update.as_ref().map(|u| u.version.clone()),
        notes: update.and_then(|u| u.body),
    })
}

/// Downloads the new version, verifies its signature, installs it and restarts the app.
/// Chats, models and settings live in the data folder and are not touched.
#[tauri::command]
async fn install_update(app: AppHandle, state: State<'_, AppState>) -> Res<()> {
    updates_configured(&app)?;
    let update = app.updater().map_err(|e| e.to_string())?
        .check().await
        .map_err(|e| format!("Could not check for updates: {e}"))?
        .ok_or("You already have the latest version.")?;
    if let Ok(paths) = state.paths() {
        state.server.stop(&app, &paths).await;
    }
    let task = "update";
    let mut received = 0u64;
    let result = update
        .download_and_install(
            |chunk, total| {
                received += chunk as u64;
                download::emit(&app, task, "Downloading the update", received, total.unwrap_or(0));
            },
            || download::emit(&app, task, "Installing", 0, 0),
        )
        .await;
    if let Err(e) = result {
        let msg = format!("The update failed: {e}");
        download::emit_end(&app, task, Some(msg.clone()));
        return Err(msg);
    }
    app.restart();
}

/// Opens a link (e.g. a source the AI cited) in the user's normal web browser.
#[tauri::command]
fn open_url(app: AppHandle, url: String) -> Res<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// The Web toggle next to the chat input.
#[tauri::command]
fn set_web_search(state: State<AppState>, enabled: bool) -> Res<()> {
    state.update_settings(|s| s.web_search = enabled)
}

#[tauri::command]
fn save_search_settings(state: State<AppState>, provider: String, brave_api_key: String, searxng_url: String) -> Res<()> {
    if !["duckduckgo", "brave", "searxng"].contains(&provider.as_str()) {
        return Err("Unknown search provider.".into());
    }
    // The SearXNG address must be a plain web address: no login details, query or fragment
    // (nothing that could carry data along with every search).
    let searxng_url = searxng_url.trim().to_string();
    if !searxng_url.is_empty() {
        let u = reqwest::Url::parse(&searxng_url).map_err(|_| "The SearXNG address isn't a valid web address.")?;
        let plain = matches!(u.scheme(), "http" | "https")
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none();
        if !plain {
            return Err("The SearXNG address must look like http://server:port (no login, ? or #).".into());
        }
    }
    state.update_settings(|s| {
        s.search_provider = provider;
        s.brave_api_key = brave_api_key.trim().into();
        s.searxng_url = searxng_url;
    })
}

/// Runs a real search with the current settings, so the user can check the provider works.
#[tauri::command]
async fn test_search(state: State<'_, AppState>) -> Res<usize> {
    let settings = state.settings();
    web::search(&settings, "local AI assistant").await.map(|r| r.len()).map_err(err)
}

// ------------------------------------------------------------------ app

fn uninstaller_data_command(remove: bool) -> i32 {
    let root = paths::load_root().unwrap_or_else(paths::default_root);
    let data = Paths::new(root);
    if !paths::is_data_folder(&data.root) {
        return 1; // nothing of ours there
    }
    if !remove {
        return 0;
    }
    let ok = paths::remove_all_data(&data).is_ok();
    paths::remove_config();
    paths::remove_window_cache();
    if ok { 0 } else { 2 }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Used by the Windows uninstaller (src-tauri/windows/hooks.nsh), with no window:
    //   --data-status  exit code 0 if there is Lychnos data to delete, 1 if not
    //   --remove-data  delete it (never following folder links), exit code 0 on success
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--data-status" || a == "--remove-data") {
        std::process::exit(uninstaller_data_command(args.iter().any(|a| a == "--remove-data")));
    }

    let http = reqwest::Client::builder()
        .user_agent(concat!("Lychnos/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .expect("HTTP client");

    let state = AppState {
        paths: RwLock::new(None),
        settings: Mutex::new(Settings::default()),
        hardware: hardware::detect(),
        server: Server::new(),
        http,
        tasks: Mutex::new(HashMap::new()),
        generation: Mutex::new(None),
        picked_folder: Mutex::new(None),
    };
    if std::env::args().any(|a| a == "--first-run-preview") {
        paths::enable_first_run_preview();
    }
    if let Some(root) = paths::load_root() {
        if let Err(e) = activate_root(&state, root) {
            eprintln!("saved data folder is not usable: {e:#}");
        }
    }

    let mut builder = tauri::Builder::default();
    // Opening Lychnos again just brings the existing window forward (a second copy would share,
    // and could stop, the first one's engine). The first-run preview may run alongside on purpose.
    if !paths::is_preview() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }));
    }
    builder
        // The window only ever shows Lychnos's own pages; links are opened in the user's browser.
        .plugin(
            tauri::plugin::Builder::<tauri::Wry, ()>::new("navigation-guard")
                .on_navigation(|_webview, url| url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost"))
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            pick_folder,
            set_root,
            overview,
            install_engine,
            install_recommended_engine,
            remove_engine,
            select_engine,
            download_model,
            cancel_task,
            delete_model,
            select_model,
            start_engine,
            stop_engine,
            engine_status,
            list_chats,
            get_chat,
            delete_chat,
            rename_chat,
            export_chat,
            send_message,
            stop_generation,
            folders,
            open_folder,
            clear_folder,
            save_preferences,
            context_options,
            hf_lookup,
            uninstall_everything,
            add_custom_model,
            check_update,
            install_update,
            open_url,
            set_web_search,
            save_search_settings,
            test_search,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                app.state::<AppState>().server.kill_now();
            }
        });
}
