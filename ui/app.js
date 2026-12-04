// Lychnos — UI logic. Talks to the Rust backend through Tauri commands and events.
const { invoke, Channel } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const ui = {
  overview: null,          // last result of `overview`
  status: { phase: "stopped", message: "" },
  progress: {},            // task -> { stage, received, total }
  chatId: null,            // open chat
  chat: null,              // open chat data
  generating: false,
};

// ------------------------------------------------------------------ helpers

function gb(bytes) {
  if (!bytes) return "0 MB";
  const g = bytes / 1024 ** 3;
  return g >= 1 ? `${g.toFixed(1)} GB` : `${Math.max(1, Math.round(bytes / 1024 ** 2))} MB`;
}

let toastTimer;
function toast(text, isError = false) {
  const t = $("#toast");
  t.textContent = text;
  t.className = "toast" + (isError ? " error" : "");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.add("hidden"), isError ? 9000 : 3500);
}

function confirmBox(text, okLabel = "Delete") {
  return new Promise((resolve) => {
    $("#modal-text").textContent = text;
    $("#modal-ok").textContent = okLabel;
    $("#modal").classList.remove("hidden");
    const done = (v) => { $("#modal").classList.add("hidden"); $("#modal-ok").onclick = $("#modal-cancel").onclick = null; resolve(v); };
    $("#modal-ok").onclick = () => done(true);
    $("#modal-cancel").onclick = () => done(false);
  });
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(String(e), true);
    throw e;
  }
}

function md(text) {
  // Answers can contain text from web pages: allow formatting only, never forms, buttons,
  // image maps or styling that could imitate the app (phishing).
  const html = DOMPurify.sanitize(marked.parse(text || "", { breaks: true, gfm: true }), {
    USE_PROFILES: { html: true }, // plain HTML only: no SVG or MathML
    FORBID_TAGS: ["form", "input", "button", "textarea", "select", "option", "style", "map", "area",
      "iframe", "object", "embed", "dialog", "details", "summary",
      "img", "picture", "video", "audio", "source"], // remote media could act as tracking pixels
    FORBID_ATTR: ["style", "class", "id", "target", "formaction"],
    ALLOW_DATA_ATTR: false, // data-* attributes drive the app's own buttons
    ALLOWED_URI_REGEXP: /^(?:https?:|#)/i,
  });
  const div = document.createElement("div");
  div.className = "md";
  div.innerHTML = html;
  div.querySelectorAll("pre").forEach((pre) => {
    const b = document.createElement("button");
    b.className = "btn small copy-code";
    b.textContent = "Copy";
    b.onclick = () => { navigator.clipboard.writeText(pre.innerText.replace(/Copy$/, "")); b.textContent = "Copied"; setTimeout(() => (b.textContent = "Copy"), 1500); };
    pre.appendChild(b);
  });
  return div;
}

// ------------------------------------------------------------------ first run

/// Lychnos always keeps its data in its own "LychnosData" folder inside the folder the user
/// picks, so it never mixes with (or deletes) other files there.
const dataFolderIn = (p) => p.replace(/[\\/]$/, "") + (/[\\/]LychnosData$/i.test(p) ? "" : "\\LychnosData");

async function boot() {
  const b = await invoke("bootstrap");
  if (b.preview) {
    document.title = "Lychnos — first-run preview";
    document.body.insertAdjacentHTML("afterbegin",
      `<div class="preview-banner">First-run preview: behaves like a brand-new install. Settings changes last only for this window and
       deleting is disabled, but chats you send and models you download are saved in the folder you pick. Pick your existing folder
       (${esc(b.defaultRoot)}) to reuse your engine and models, or another folder to see an empty setup.</div>`);
  }
  if (!b.root) {
    let chosen = b.defaultRoot;
    $("#fr-path").textContent = chosen;
    $("#fr-change").onclick = async () => {
      const p = await call("pick_folder");
      if (p) { chosen = dataFolderIn(p); $("#fr-path").textContent = chosen; }
    };
    $("#fr-continue").onclick = async () => {
      await call("set_root", { path: chosen });
      $("#first-run").classList.add("hidden");
      startApp(true);
    };
    $("#first-run").classList.remove("hidden");
    return;
  }
  startApp(false);
}

async function startApp(firstRun) {
  $("#app").classList.remove("hidden");
  await refresh();
  setStatus(ui.overview.status);
  await loadChats();
  showChat(null);
  const ov = ui.overview;
  const engineOk = ov.engines.some((e) => e.installed && e.build.id === ov.settings.engine);
  const modelOk = ov.models.some((m) => m.installed && m.model.id === ov.settings.model);
  if (firstRun || !engineOk || !modelOk) {
    switchView("setup");
  } else if (ov.settings.autoStart && ov.status.phase === "stopped") {
    invoke("start_engine").catch(() => {});
  }
  if (ov.settings.checkUpdates) {
    invoke("check_update")
      .then((u) => { if (u.available) toast(`Lychnos ${u.available} is available — Settings → Updates.`); })
      .catch(() => {}); // offline or not set up: stay quiet
  }
}

// ------------------------------------------------------------------ navigation

function switchView(name) {
  document.querySelectorAll(".tab").forEach((t) => t.classList.toggle("active", t.dataset.view === name));
  document.querySelectorAll(".view").forEach((v) => v.classList.toggle("hidden", v.id !== `view-${name}`));
  if (name === "setup") refresh();
  if (name === "settings") renderSettings();
  if (name === "chat") $("#input").focus();
}
document.querySelectorAll(".tab").forEach((t) => (t.onclick = () => switchView(t.dataset.view)));

// ------------------------------------------------------------------ engine status

function setStatus(s) {
  ui.status = s;
  const busy = ["starting", "loading", "testing"].includes(s.phase);
  $("#status-dot").className = "dot " + (s.phase === "ready" ? "ready" : busy ? "busy" : s.phase === "error" ? "error" : "");
  $("#status-text").textContent = s.phase === "error" ? "Error — see the chat for details" : s.message;
  $("#status-text").title = s.message;
  const power = $("#power");
  power.textContent = s.phase === "stopped" || s.phase === "error" ? "Start" : "Stop";
  renderLock();
}

$("#power").onclick = async () => {
  if (ui.status.phase === "stopped" || ui.status.phase === "error") {
    invoke("start_engine").catch((e) => { if (!String(e).includes("first")) return; toast(String(e), true); switchView("setup"); });
  } else {
    await call("stop_engine");
  }
};

listen("engine-status", (e) => setStatus(e.payload));

/// The chat is only usable when the model is loaded and has passed the test question.
function renderLock() {
  const lock = $("#lock");
  const ov = ui.overview;
  const s = ui.status;
  const ready = s.phase === "ready";
  $("#input").disabled = !ready && !ui.generating;
  $("#send").disabled = !ready && !ui.generating;
  if (ready || !ov) { lock.classList.add("hidden"); return; }

  const engineOk = ov.engines.some((e) => e.installed && e.build.id === ov.settings.engine);
  const modelOk = ov.models.some((m) => m.installed && m.model.id === ov.settings.model);
  let html;
  if (!engineOk || !modelOk) {
    const what = !engineOk ? "an AI engine" : "a model";
    html = `<div class="text"><b>Almost there.</b><div class="muted small">Install ${what} in Setup before chatting.</div></div>
            <button class="btn primary" data-goto="setup">Open Setup</button>`;
  } else if (["starting", "loading", "testing"].includes(s.phase)) {
    html = `<div class="spinner"></div><div class="text"><b>Getting ready…</b><div class="muted small">${esc(s.message)}</div></div>`;
  } else if (s.phase === "error") {
    html = `<div class="text"><b>The AI could not start.</b><div class="muted small">${esc(s.message)}</div></div>
            <button class="btn" data-open="logs">Logs</button><button class="btn primary" data-start>Try again</button>`;
  } else {
    html = `<div class="text"><b>The AI is stopped.</b><div class="muted small">Start it to chat. It uses memory only while running.</div></div>
            <button class="btn primary" data-start>Start AI</button>`;
  }
  lock.innerHTML = `<div class="card">${html}</div>`;
  lock.classList.remove("hidden");
}

document.addEventListener("click", (e) => {
  const t = e.target.closest("[data-goto],[data-start],[data-open]");
  if (!t || t.closest(".md, #messages")) return; // never from AI answers or chat content
  if (t.dataset.goto) switchView(t.dataset.goto);
  if (t.hasAttribute("data-start")) invoke("start_engine").catch(() => {});
  if (t.dataset.open) call("open_folder", { key: t.dataset.open });
});

// ------------------------------------------------------------------ setup

async function refresh() {
  ui.overview = await call("overview");
  renderSetup();
  renderLock();
  renderWebToggle();
}

function progressBar(task) {
  const p = ui.progress[task];
  if (!p) return "";
  const pct = p.total ? Math.min(100, (p.received / p.total) * 100) : null;
  const label = p.total ? `${esc(p.stage)} — ${gb(p.received)} of ${gb(p.total)} (${pct.toFixed(0)}%)` : esc(p.stage) + "…";
  return `<div class="bar" data-bar="${esc(task)}"><div class="track"><div class="fill ${pct === null ? "indeterminate" : ""}" style="${pct === null ? "" : `width:${pct}%`}"></div></div><span>${label}</span></div>`;
}

function renderSetup() {
  const ov = ui.overview;
  if (!ov) return;
  const hw = ov.hardware;
  const engineOk = ov.engines.some((e) => e.installed && e.build.id === ov.settings.engine);
  const modelOk = ov.models.some((m) => m.installed && m.model.id === ov.settings.model);
  const ready = ui.status.phase === "ready";

  $("#setup-steps").innerHTML = [
    ["AI engine", engineOk],
    ["Model", modelOk],
    ["Ready to chat", ready],
  ].map(([n, ok], i) => `<div class="step ${ok ? "done" : "todo"}"><b>${ok ? "✓" : i + 1}. ${n}</b><span class="muted small">${ok ? "Done" : i === 2 ? "Start the AI" : "To do"}</span></div>`).join("");

  const gpus = hw.gpus.length
    ? hw.gpus.map((g) => `<div><span>GPU (${g.integrated ? "built-in" : "graphics card"})</span>${esc(g.name)}${g.integrated ? "" : ` · ${g.vramGb} GB`}</div>`).join("")
    : `<div><span>GPU</span>None detected</div>`;
  $("#hw").innerHTML = `<div class="hw-grid">
      <div><span>Processor</span>${esc(hw.cpuName)} · ${hw.cpuCores} cores</div>
      <div><span>Memory (RAM)</span>${hw.ramGb} GB</div>${gpus}</div>`;

  // Engines
  const rec = ov.engineRecommendation;
  const recBuild = ov.engines.find((e) => e.build.id === rec.build);
  const anyInstalled = ov.engines.some((e) => e.installed);
  const recBusy = ov.engines.some((e) => e.busy);
  $("#engine-rec").innerHTML = anyInstalled ? "" : `<div class="rec"><div class="text"><b>Recommended: ${esc(recBuild.build.label)}</b>
      <div class="muted small">${esc(rec.reason)}${rec.fallbacks.length ? " If it does not work on this PC, the next best option is installed automatically." : ""}</div></div>
      <button class="btn primary" id="install-rec" ${recBusy ? "disabled" : ""}>Install recommended</button></div>`;
  const ir = $("#install-rec");
  if (ir) ir.onclick = async () => {
    ir.disabled = true;
    try { const id = await invoke("install_recommended_engine"); toast(`Engine installed: ${ov.engines.find((e) => e.build.id === id).build.label}`); }
    catch (e) { if (String(e) !== "Cancelled") toast(String(e), true); }
    refresh();
  };

  $("#engines").innerHTML = ov.engines.map((e) => {
    const b = e.build, inUse = ov.settings.engine === b.id && e.installed;
    const task = `engine:${b.id}`;
    const badges = [
      b.id === rec.build ? `<span class="badge rec">Recommended</span>` : "",
      b.experimental ? `<span class="badge exp">Experimental</span>` : "",
      inUse ? `<span class="badge on">In use</span>` : e.installed ? `<span class="badge">Installed</span>` : "",
    ].join("");
    let actions;
    if (e.busy) actions = `<button class="btn small" data-cancel="${task}">Cancel</button>`;
    else if (e.installed) actions = (inUse ? "" : `<button class="btn small" data-use-engine="${b.id}">Use</button>`) + `<button class="btn small danger" data-remove-engine="${b.id}">Remove</button>`;
    else actions = `<button class="btn small" data-install-engine="${b.id}">Install</button>`;
    const detail = e.installed ? ` · version ${esc(e.installed.version)}${e.installed.devices.length ? " · " + esc(e.installed.devices.join(", ")) : ""}` : "";
    return `<div class="item"><div class="name">${esc(b.label)} ${badges}</div><div class="actions">${actions}</div>
      <div class="desc">${esc(b.description)}${detail}</div>${e.busy ? `<div class="bar-slot">${progressBar(task)}</div>` : ""}</div>`;
  }).join("");

  // Models
  $("#models").innerHTML = ov.models.map((m) => {
    const x = m.model, inUse = ov.settings.model === x.id && m.installed;
    const task = `model:${x.id}`;
    const badges = [
      x.id === ov.recommendedModel ? `<span class="badge rec">Recommended</span>` : "",
      x.custom ? `<span class="badge custom">Added by you</span>` : "",
      inUse ? `<span class="badge on">In use</span>` : m.installed ? `<span class="badge">Downloaded</span>` : "",
    ].join("");
    let actions;
    if (m.busy) actions = `<button class="btn small" data-cancel="${task}">Cancel</button>`;
    else if (m.installed) actions = (inUse ? "" : `<button class="btn small" data-use-model="${x.id}">Use</button>`) + `<button class="btn small danger" data-delete-model="${x.id}">Delete</button>`;
    else actions = `<button class="btn small" data-download-model="${x.id}">${m.partialBytes ? "Resume" : "Download"} · ${x.downloadGb} GB</button>`
      + (x.custom ? `<button class="btn small danger" data-delete-model="${x.id}">Remove</button>` : "");
    return `<div class="item"><div class="name"><span class="fit ${m.fit}" title="${esc(m.fitNote)}"></span>${esc(x.name)} ${badges}</div>
      <div class="actions">${actions}</div>
      <div class="desc">${esc(x.notes)} · needs ~${x.needGb} GB · <span title="Fit">${esc(m.fitNote)}</span>${m.partialBytes && !m.busy ? ` · ${gb(m.partialBytes)} already downloaded` : ""}
        ${x.license ? `<br>License: <a href="https://huggingface.co/${esc(x.repo)}">${esc(x.license)}</a>` : ""}</div>
      ${m.busy ? progressBar(task) : ""}</div>`;
  }).join("");
}

// Setup buttons (event delegation, so re-rendering keeps them working)
$("#view-setup").addEventListener("click", async (e) => {
  const t = e.target.closest("button");
  if (!t) return;
  const d = t.dataset;
  try {
    if (d.cancel) { await call("cancel_task", { task: d.cancel }); return; }
    if (d.installEngine) {
      const p = invoke("install_engine", { id: d.installEngine });
      setTimeout(refresh, 300);
      await p.catch((err) => { if (String(err) !== "Cancelled") toast(String(err), true); });
    }
    if (d.useEngine) await call("select_engine", { id: d.useEngine });
    if (d.removeEngine && (await confirmBox("Remove this engine build? You can install it again later.", "Remove")))
      await call("remove_engine", { id: d.removeEngine });
    if (d.downloadModel) {
      const m = ui.overview.models.find((x) => x.model.id === d.downloadModel);
      if (m.fit === "tooBig" && !(await confirmBox(`${m.model.name} is probably too big for this PC (${m.fitNote}). Download anyway?`, "Download"))) return;
      await downloadModel(m.model.id, m.model.name);
    }
    if (d.useModel) await call("select_model", { id: d.useModel });
    if (d.deleteModel) {
      const m = ui.overview.models.find((x) => x.model.id === d.deleteModel);
      const text = m && m.model.custom
        ? `Remove ${m.model.name} from Lychnos and delete its file? You can add it again from its Hugging Face link.`
        : "Delete this model from the PC? You can download it again later.";
      if (await confirmBox(text)) await call("delete_model", { id: d.deleteModel });
    }
    if (d.hfAdd) await addFromHuggingFace(d.hfRepo, d.hfAdd, t);
  } catch { /* shown by call() */ }
  refresh();
});

async function downloadModel(id, name) {
  const p = invoke("download_model", { id });
  setTimeout(refresh, 300);
  await p.then(() => toast(`${name} downloaded and verified.`))
    .catch((err) => { if (String(err) !== "Cancelled") toast(String(err), true); });
}

// ------------------------------------------------------------------ add a model from Hugging Face

$("#hf-form").onsubmit = async (e) => {
  e.preventDefault();
  const link = $("#hf-link").value.trim();
  if (!link) return;
  const box = $("#hf-results");
  $("#hf-go").disabled = true;
  box.innerHTML = `<div class="bar"><div class="track"><div class="fill indeterminate"></div></div><span>Looking up the model…</span></div>`;
  try {
    renderHfResults(await invoke("hf_lookup", { link }));
  } catch (err) {
    box.innerHTML = `<p class="small" style="color: var(--bad)">${esc(err)}</p>`;
  } finally {
    $("#hf-go").disabled = false;
  }
};

function renderHfResults(r) {
  const head = `<div class="hf-head"><b>${esc(r.repo)}</b> · License: <a href="https://huggingface.co/${esc(r.repo)}">${esc(r.license || "see the model page")}</a>
    <div class="muted small">Pick a size. Smaller files are faster and need less memory; larger ones are a bit smarter.
    ${r.splitFilesSkipped ? ` ${r.splitFilesSkipped} very large files split into parts are not shown (not supported yet).` : ""}</div></div>`;
  const rows = r.files.map((f) => {
    const badges = (f.recommended ? `<span class="badge rec">Recommended</span>` : "")
      + (f.addedAs ? `<span class="badge">Already added</span>` : "");
    const action = f.addedAs
      ? `<button class="btn small" disabled>Added</button>`
      : `<button class="btn small primary" data-hf-add="${esc(f.path)}" data-hf-repo="${esc(r.repo)}" data-hf-fit="${f.fit}">Add &amp; download · ${gb(f.sizeBytes)}</button>`;
    return `<div class="item ${f.path === r.preselect ? "preselect" : ""}">
      <div class="name"><span class="fit ${f.fit}" title="${esc(f.fitNote)}"></span>${esc(f.quant)} ${badges}</div>
      <div class="actions">${action}</div>
      <div class="desc">${esc(f.path)} · needs ~${f.needGb} GB · ${esc(f.fitNote)}</div></div>`;
  }).join("");
  $("#hf-results").innerHTML = head + rows;
  const pre = $("#hf-results .preselect");
  if (pre) pre.scrollIntoView({ block: "nearest" });
}

async function addFromHuggingFace(repo, path, button) {
  if (button.dataset.hfFit === "tooBig" &&
      !(await confirmBox("This file is probably too big for this PC's memory. Add and download it anyway?", "Add"))) return;
  button.disabled = true;
  const id = await call("add_custom_model", { repo, path });
  $("#hf-results").innerHTML = "";
  $("#hf-link").value = "";
  await refresh();
  const m = ui.overview.models.find((x) => x.model.id === id);
  document.querySelector(`[data-download-model="${CSS.escape(id)}"]`)?.closest(".item")?.scrollIntoView({ block: "center" });
  await downloadModel(id, m ? m.model.name : "The model");
}

let progressRender = null;
listen("progress", (e) => {
  const p = e.payload;
  if (p.task === "update") {
    if (p.done) { delete ui.progress.update; $("#update-bar").innerHTML = ""; return; }
    ui.progress.update = p;
    $("#update-bar").innerHTML = progressBar("update");
    return;
  }
  if (p.done) {
    delete ui.progress[p.task];
    refresh();
    return;
  }
  ui.progress[p.task] = p;
  const bar = document.querySelector(`[data-bar="${CSS.escape(p.task)}"]`);
  if (bar) bar.outerHTML = progressBar(p.task);
  else if (!progressRender) progressRender = setTimeout(() => { progressRender = null; renderSetup(); }, 200);
});

// ------------------------------------------------------------------ settings

async function renderSettings() {
  const b = await invoke("bootstrap");
  $("#set-root").textContent = b.root;
  const ov = ui.overview || (await call("overview"));
  await renderContextOptions();
  $("#pref-auto").checked = ov.settings.autoStart;
  $("#pref-updates").checked = ov.settings.checkUpdates;
  $("#app-version").textContent = b.version;
  $("#search-provider").value = ov.settings.searchProvider;
  $("#brave-key").value = ov.settings.braveApiKey;
  $("#searxng-url").value = ov.settings.searxngUrl;
  $("#search-test-result").textContent = "";
  showProviderFields();
  const folders = await call("folders");
  $("#folders").innerHTML = folders.map((f) => `<div class="folder"><div><b>${esc(f.label)}</b><div class="muted small">${esc(f.path)}</div></div>
      <span class="size">${gb(f.bytes)}</span>
      <button class="btn small" data-open="${f.key}">Open</button>
      <button class="btn small danger" data-clear="${f.key}" ${f.bytes ? "" : "disabled"}>Delete all</button></div>`).join("");
}

$("#folders").addEventListener("click", async (e) => {
  const t = e.target.closest("[data-clear]");
  if (!t) return;
  const label = t.closest(".folder").querySelector("b").textContent;
  // Windows asks for confirmation itself (a native dialog the page can't click).
  try { await invoke("clear_folder", { key: t.dataset.clear }); toast(`${label}: deleted.`); }
  catch (err) { if (String(err) !== "Cancelled") toast(String(err), true); }
  await refresh();
  if (t.dataset.clear === "chats") { await loadChats(); showChat(null); }
  renderSettings();
});

const kLabel = (n) => `${Math.round(n / 1024)}K`;

/// Context sizes with their memory estimate for the selected model. Sizes this PC can't
/// handle are disabled; tight ones are marked. The engine double-checks free memory at start.
async function renderContextOptions() {
  const sel = $("#pref-ctx");
  let c;
  try { c = await invoke("context_options"); } catch (e) { c = null; }
  if (!c || !c.options.length) {
    sel.innerHTML = `<option value="0">Auto (recommended)</option>`;
    sel.value = "0";
    $("#ctx-note").textContent = "Download and select a model to see how much memory each size needs.";
    return;
  }
  const opt = (o) => {
    const tag = o.fit === "tooBig" ? " — too big for this PC" : o.fit === "tight" ? " — ⚠ tight" : "";
    return `<option value="${o.value}" ${o.fit === "tooBig" ? "disabled" : ""}>${kLabel(o.value)} · ~${o.needGb} GB${tag}</option>`;
  };
  sel.innerHTML = `<option value="0">Auto (recommended) — ${kLabel(c.auto)} for this PC</option>` + c.options.map(opt).join("");
  const current = c.options.find((o) => o.value === c.selected);
  sel.value = current && current.fit !== "tooBig" ? String(c.selected) : "0";
  $("#ctx-note").textContent =
    `Estimates for ${c.modelName || "the selected model"}, including the model itself. Its maximum is ${kLabel(c.modelMax)}. ` +
    `When the AI starts, Lychnos checks the memory that is actually free and lowers the context if needed, ` +
    `so the PC never runs out of memory.`;
}

const savePrefs = () => call("save_preferences", {
  ctxSize: Number($("#pref-ctx").value),
  autoStart: $("#pref-auto").checked,
  checkUpdates: $("#pref-updates").checked,
}).then(() => { refresh(); toast("Saved. A new context size applies the next time the AI starts."); });
$("#pref-updates").onchange = savePrefs;

// Updates
$("#update-check").onclick = async () => {
  const status = $("#update-status");
  status.textContent = "Checking…";
  $("#update-install").classList.add("hidden");
  $("#update-notes").classList.add("hidden");
  try {
    const u = await invoke("check_update");
    if (u.available) {
      status.textContent = `→ version ${u.available} is available.`;
      $("#update-install").classList.remove("hidden");
      if (u.notes) { $("#update-notes").textContent = u.notes; $("#update-notes").classList.remove("hidden"); }
    } else {
      status.textContent = "✓ You have the latest version.";
    }
  } catch (e) {
    status.textContent = "✗ " + e;
  }
};
$("#update-install").onclick = async () => {
  if (!(await confirmBox("Install the update now? The AI will stop and Lychnos will restart. Your chats, models and settings are kept.", "Update"))) return;
  $("#update-install").disabled = $("#update-check").disabled = true;
  try { await invoke("install_update"); } // the app restarts when done
  catch (e) { toast(String(e), true); $("#update-install").disabled = $("#update-check").disabled = false; }
};
$("#pref-ctx").onchange = async () => {
  const o = $("#pref-ctx").selectedOptions[0];
  if (o && o.textContent.includes("⚠") &&
      !(await confirmBox("This context size leaves little memory for other programs and may slow the PC down. Use it anyway?", "Use it"))) {
    renderContextOptions();
    return;
  }
  savePrefs();
};
$("#pref-auto").onchange = savePrefs;

$("#set-root-change").onclick = async () => {
  const picked = await call("pick_folder");
  if (!picked) return;
  const p = dataFolderIn(picked);
  if (!(await confirmBox(`Use "${p}" as the data folder? The AI will stop. Existing data is not moved.`, "Change"))) return;
  await call("set_root", { path: p });
  await refresh();
  await loadChats();
  showChat(null);
  renderSettings();
};

$("#uninstall-all").onclick = async () => {
  // Windows asks for confirmation itself (a native dialog the page can't click).
  $("#uninstall-all").disabled = true;
  try {
    const r = await invoke("uninstall_everything");
    const kept = r.folderKept ? ` The folder ${r.folderKept} was kept because it also contains files that aren't Lychnos's.` : "";
    if (r.uninstallerStarted) {
      toast("All Lychnos data was deleted. Windows' uninstaller is opening; Lychnos will close." + kept);
    } else {
      toast("All Lychnos data was deleted." + kept + " This copy wasn't installed with the installer, so there is nothing to uninstall.");
      setTimeout(() => location.reload(), 2500);
    }
  } catch (e) {
    if (String(e) !== "Cancelled") toast(String(e), true);
    $("#uninstall-all").disabled = false;
  }
};

// ------------------------------------------------------------------ chats

async function loadChats() {
  const list = await call("list_chats");
  $("#chats").innerHTML = list.length
    ? list.map((c) => `<div class="chat-item ${c.id === ui.chatId ? "active" : ""}" data-id="${esc(c.id)}">
        <span class="title" title="${esc(c.title)}">${esc(c.title)}</span>
        <button class="icon-btn" data-rename title="Rename">✎</button>
        <button class="icon-btn" data-export title="Export as Markdown">⤓</button>
        <button class="icon-btn" data-del title="Delete">✕</button></div>`).join("")
    : `<div class="empty">No chats yet.</div>`;
}

$("#chats").addEventListener("click", async (e) => {
  const item = e.target.closest(".chat-item");
  if (!item) return;
  const id = item.dataset.id;
  if (e.target.closest("[data-del]")) {
    if (!(await confirmBox("Delete this chat permanently?"))) return;
    await call("delete_chat", { id });
    if (ui.chatId === id) showChat(null);
    loadChats();
  } else if (e.target.closest("[data-rename]")) {
    const span = item.querySelector(".title");
    span.contentEditable = "true";
    span.focus();
    document.getSelection().selectAllChildren(span);
    const finish = async (save) => {
      span.contentEditable = "false";
      span.onblur = span.onkeydown = null;
      if (save && span.textContent.trim()) await call("rename_chat", { id, title: span.textContent.trim() });
      loadChats();
    };
    span.onkeydown = (k) => { if (k.key === "Enter") { k.preventDefault(); finish(true); } if (k.key === "Escape") finish(false); };
    span.onblur = () => finish(true);
  } else if (e.target.closest("[data-export]")) {
    const path = await call("export_chat", { id });
    toast(`Exported to ${path}`);
  } else if (!ui.generating) {
    showChat(id);
  }
});

$("#new-chat").onclick = () => { if (!ui.generating) { showChat(null); switchView("chat"); } };

async function showChat(id) {
  ui.chatId = id;
  ui.chat = id ? await call("get_chat", { id }) : null;
  renderMessages();
  document.querySelectorAll(".chat-item").forEach((el) => el.classList.toggle("active", el.dataset.id === id));
  $("#input").focus();
}

function messageEl(m) {
  const wrap = document.createElement("div");
  wrap.className = `msg ${m.role}`;
  const bubble = document.createElement("div");
  bubble.className = "bubble";
  if (m.role === "user") {
    bubble.textContent = m.content;
  } else {
    if (m.tools && m.tools.length) bubble.appendChild(toolsEl(m.tools));
    if (m.reasoning) {
      const det = document.createElement("details");
      det.className = "reasoning";
      det.innerHTML = `<summary>Thought process</summary>`;
      const body = document.createElement("div");
      body.className = "md";
      body.textContent = m.reasoning;
      det.appendChild(body);
      bubble.appendChild(det);
    }
    bubble.appendChild(md(m.content));
  }
  wrap.appendChild(bubble);
  return wrap;
}

const host = (url) => { try { return new URL(url).hostname.replace(/^www\./, ""); } catch { return ""; } };

/// The web searches and pages the AI used, each expandable to its links.
function toolsEl(tools) {
  const box = document.createElement("div");
  box.className = "tools";
  for (const t of tools) {
    const det = document.createElement("details");
    det.className = "tool" + (t.running ? " running" : "") + (t.ok === false ? " failed" : "");
    const label = t.kind === "search"
      ? `🔎 Searched “${esc(t.input)}”`
      : `📄 Read ${esc(t.detail && t.detail !== t.input ? t.detail : host(t.input) || t.input)}`;
    const extra = t.running ? "" : t.ok === false ? ` — failed: ${esc(t.detail)}` : t.kind === "search" ? ` · ${esc(t.detail)}` : "";
    det.innerHTML = `<summary>${label}${extra}</summary>` + (t.sources && t.sources.length
      ? `<ul>${t.sources.map((s) => `<li>${/^https?:\/\//i.test(s.url) ? `<a href="${esc(s.url)}">${esc(s.title || s.url)}</a>` : esc(s.title || s.url)}<span class="host">${esc(host(s.url))}</span></li>`).join("")}</ul>`
      : "");
    box.appendChild(det);
  }
  return box;
}

// Links open in the normal web browser, never inside the app (left or middle click).
const openLink = async (e) => {
  const a = e.target.closest("a[href]");
  if (!a) return;
  e.preventDefault();
  if (e.type === "auxclick" && e.button !== 1) return;
  const url = a.getAttribute("href");
  if (!/^https?:\/\//i.test(url)) return;
  // A link the AI wrote inside its answer could have been shaped by a web page (e.g. with
  // your conversation hidden in the address): show the full address and ask first.
  // Links in the list of searched/read pages, and links in the app itself, open directly.
  if (a.closest(".md") && !(await confirmBox(`Open this link in your browser?\n\n${url}`, "Open"))) return;
  call("open_url", { url });
};
document.addEventListener("click", openLink);
document.addEventListener("auxclick", openLink);

function renderMessages() {
  const box = $("#messages");
  box.innerHTML = "";
  if (!ui.chat || !ui.chat.messages.length) {
    box.innerHTML = `<div class="welcome-chat"><div><div class="logo big"></div><h2>How can I help?</h2>
      <p>Everything you write stays on this PC.</p></div></div>`;
    return;
  }
  ui.chat.messages.forEach((m) => box.appendChild(messageEl(m)));
  box.scrollTop = box.scrollHeight;
}

// Composer
const input = $("#input");
const autosize = () => { input.style.height = "auto"; input.style.height = Math.min(input.scrollHeight, 220) + "px"; };
input.addEventListener("input", autosize);
input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); $("#composer").requestSubmit(); }
});

$("#composer").onsubmit = async (e) => {
  e.preventDefault();
  if (ui.generating) { invoke("stop_generation"); return; }
  const text = input.value.trim();
  if (!text || ui.status.phase !== "ready") return;
  input.value = "";
  autosize();

  if (!ui.chat) ui.chat = { id: null, title: "", messages: [] };
  ui.chat.messages.push({ role: "user", content: text });
  renderMessages();

  // Live assistant message
  const box = $("#messages");
  const live = { role: "assistant", content: "", reasoning: "", tools: [] };
  const el = messageEl(live);
  el.querySelector(".bubble").classList.add("typing");
  box.appendChild(el);
  box.scrollTop = box.scrollHeight;

  let frame = null;
  const paint = () => {
    frame = null;
    const atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 80;
    const fresh = messageEl(live);
    if (live.reasoning && !live.content) fresh.querySelector("details")?.setAttribute("open", "");
    fresh.querySelector(".bubble").classList.add("typing");
    el.replaceChildren(...fresh.childNodes);
    if (atBottom) box.scrollTop = box.scrollHeight;
  };

  const channel = new Channel();
  channel.onmessage = (ev) => {
    if (ev.kind === "started") {
      if (ui.chatId !== ev.chatId) { ui.chatId = ev.chatId; loadChats(); }
    } else if (ev.kind === "token") live.content += ev.text;
    else if (ev.kind === "reasoning") live.reasoning += ev.text;
    else if (ev.kind === "tool") {
      const t = { ...ev.tool, running: ev.running };
      const i = live.tools.findIndex((x) => x.running && x.kind === t.kind && x.input === t.input);
      if (i >= 0) live.tools[i] = t; else live.tools.push(t);
    } else if (ev.kind === "error") {
      el.className = "msg assistant error";
      el.querySelector(".bubble").textContent = ev.message;
      return;
    }
    if (!frame) frame = requestAnimationFrame(paint);
  };

  setGenerating(true);
  try {
    const id = await invoke("send_message", { chatId: ui.chatId, text, onEvent: channel });
    ui.chatId = id;
    ui.chat = await invoke("get_chat", { id });
    renderMessages();
  } catch (err) {
    toast(String(err), true);
  } finally {
    setGenerating(false);
    loadChats();
  }
};

// ------------------------------------------------------------------ web search

function renderWebToggle() {
  const on = !!ui.overview?.settings.webSearch;
  const b = $("#web-toggle");
  b.classList.toggle("on", on);
  b.textContent = on ? "🌐 Web: on" : "🌐 Web";
  b.title = on
    ? "Web search is ON: the AI may search the internet. Only the search words and pages it opens leave this PC. Click to turn off."
    : "Web search is off: the AI only uses what it already knows. Click to let it search the internet.";
}

$("#web-toggle").onclick = async () => {
  const on = !ui.overview.settings.webSearch;
  await call("set_web_search", { enabled: on });
  ui.overview.settings.webSearch = on;
  renderWebToggle();
  toast(on ? "Web search on: the AI can look things up online." : "Web search off: nothing leaves this PC.");
  $("#input").focus();
};

function showProviderFields() {
  const p = $("#search-provider").value;
  document.querySelectorAll(".provider-field").forEach((el) => el.classList.toggle("hidden", el.dataset.provider !== p));
}
$("#search-provider").onchange = showProviderFields;

const saveSearch = () => call("save_search_settings", {
  provider: $("#search-provider").value,
  braveApiKey: $("#brave-key").value,
  searxngUrl: $("#searxng-url").value,
});
$("#search-save").onclick = async () => { await saveSearch(); await refresh(); toast("Search settings saved."); };
$("#search-test").onclick = async () => {
  const out = $("#search-test-result");
  out.textContent = "Searching…";
  try {
    await saveSearch();
    const n = await invoke("test_search");
    out.textContent = n ? `✓ Works (${n} results).` : "The search returned no results.";
  } catch (e) {
    out.textContent = "✗ " + e;
  }
  refresh();
};

function setGenerating(on) {
  ui.generating = on;
  $("#send").textContent = on ? "Stop" : "Send";
  $("#send").classList.toggle("danger", on);
  renderLock();
}

boot();
