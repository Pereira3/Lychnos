# Roadmap

## Phases

| Phase | What | Status |
|---|---|---|
| 1 | Engine install + recommendation, in-app model download, start/stop, streaming chat saved as files | ✅ Done (tested on Intel Arc Pro B390 / Vulkan / Qwen3 30B-A3B) |
| 4a | Web search and page reading as model tools, off by default | ✅ Built — search + page reading verified live; end-to-end chat test pending |
| 2 | Attach files and images to chats (vision models) | Planned |
| 3 | Image generation (stable-diffusion.cpp, same engine-recommendation approach) | Planned |
| 4b | MCP tools (local files, other apps) | Planned |
| 5 | Agent mode (multi-step tasks chaining tools) | Planned |
| — | Linux support | Later |

## Open items

### Memory spike while loading a model on built-in GPUs
- **Seen:** 2026-12-04, loading Qwen3 30B-A3B (18.6 GB) with the Vulkan build on an Intel Arc Pro B390 (integrated, 64 GB RAM).
  The PC ran critically low on memory during load; after loading, the engine used ~19 GB and 16 GB was free.
- **Hypothesis (unverified):** with an integrated GPU, the model briefly exists twice in RAM: the memory-mapped
  file and the GPU's copy of it.
- **To do:** measure peak memory during load with and without `--no-mmap`; if confirmed, pass `--no-mmap` for
  GPU builds on integrated GPUs.
- Partly mitigated: the engine now only starts when the model + context fit in the memory free at that moment
  (see "Context size safety"), but that check does not include a possible temporary double copy during loading.

### Context size safety — ✅ done (2026-12-04)
- The model file's header is read (`gguf.rs`) to compute the memory each context size needs
  (`context.rs`: model + KV cache + buffers, including sliding-window models like Gemma 3 / gpt-oss).
- Settings: **Auto** (default; largest size up to 32K that fits comfortably), sizes that don't fit are
  disabled, tight ones are marked and need confirmation; never above the model's trained maximum.
- At start: free RAM is measured; the context is lowered automatically if needed (the status says so), and
  the engine refuses to start with a clear message if even 4K won't fit. One chat slot (`--parallel 1`).
- **Possible next steps:** estimate for discrete GPUs using *free* VRAM (DXGI `QueryVideoMemoryInfo`) instead of
  total; a quantized KV cache option (`--cache-type-k q8_0`) to halve its memory; warn during a chat when the
  conversation approaches the context limit.

### Security hardening
- ✅ Downloads verified against the SHA-256 the source publishes (Hugging Face `lfs.oid`, GitHub asset
  `digest`); mismatches are deleted. Nothing to maintain: the fingerprints come from the sources.
  Models downloaded before this check were not verified; a "verify my models" button could re-check them.
- ✅ The engine requires a random per-session access key (`LLAMA_API_KEY`, passed via the environment), so other
  programs on the PC and web pages in the browser can't use it. Verified: requests without it get HTTP 401.
- ✅ App updates are signature-verified (updater key).
- ✅ Independent security review (2026-12-04) fixed: page reader only reaches public addresses (checked on the
  resolved IP and on every redirect, no proxy, 3 MB cap); `read_page` limited to URLs from search results or the
  user's own messages (prevents exfiltrating the chat via crafted URLs); IDs from the UI validated (no path
  traversal); stricter Markdown sanitizing + CSP (`form-action`, `base-uri`, `object-src`, `frame-src`) + a
  navigation guard; downloads fail closed without a published fingerprint; data folder marked with `.lychnos`
  and never deleted from unless marked; leftover-engine cleanup only kills our own engine exe; GGUF header
  sanity limits; unique custom model IDs; single-instance app; CI actions pinned to commit SHAs.
- ✅ Second independent review (2026-12-04) fixed: DuckDuckGo/SearXNG "!bang" redirect leak (searches never
  follow redirects; bangs removed from queries); IPv4-in-IPv6 forms; UI `data-*` attributes stripped from
  answers and app buttons ignore clicks inside answers; URL fragments dropped from page reads; folder links
  (junctions) never emptied through, in the app and the uninstaller; first-run preview never writes settings or
  deletes; pointer files written in a safe order; CI checkout without persisted credentials, `--locked` tests,
  and a `release` environment requiring approval; RELEASING.md no longer overclaims what the update key protects.
- ✅ Prompt-injection hardening (inspired by moodle-obsidian-mcp's sanitizer): hidden HTML and invisible Unicode
  removed before the model reads web text; web text fenced with unguessable markers ("spotlighting"); remote
  media stripped from answers.
- ✅ Dependency audit: `zip` upgraded (6 RustSec advisories, none reachable from Lychnos's use); `chrono`
  replaced by `jiff`. Remaining "unmaintained" notices are transitive (Tauri; zbus/zvariant are Linux-only).
- ✅ Third independent review (2026-12-04) fixed: crash on deeply nested pages (depth limit + fast "nesting bomb"
  cut, parsing off the async threads); uninstaller deletion moved into the app (`lychnos.exe --remove-data`,
  never follows links at any depth; also removes the WebView2 cache); data folders outside the user profile
  restricted to the user (icacls), network folders refused; "choose No when upgrading" in the uninstall question;
  engine always located inside its own folder; `LLAMA_*`/`GGML_*` environment variables not passed to the engine,
  `--no-webui`; deleted chats no longer reappear. Hardening: data folder only from the folder dialog or default;
  SearXNG URL validated; native confirmation for "Delete all" / "Delete everything"; links in AI answers confirmed
  with the full address; DOMPurify HTML-only profile; tool calls capped per turn and Stop honoured between them;
  built-in and user-added models pinned to an exact revision + SHA-256; free-disk-space check and stall timeout
  for downloads; fsync before atomic renames; GGUF header limits and saturating math; no build cache in the
  signing job; the `release` environment limited to `v*` tags.
- ✅ Fourth review (2026-12-04) fixed: the nesting pre-scan now follows the browser's rules (unmatched end tags,
  raw-text elements, comments, optional end tags, `/>` only in SVG/MathML), is strictly linear, caps start tags,
  and page processing has a 10 s hard limit; data folders outside the profile must be owned by this user, are
  locked on every start (whole access list replaced via SetNamedSecurityInfoW), and engine files must be owned by
  this user; percent-decoding can't panic; unique temp names for atomic writes; in-app uninstall passes
  `/DELETEAPPDATA`; native dialogs attached to the window; README claims narrowed.
- ✅ Fifth review (2026-12-04): pages are now parsed piece by piece with a hard budget (200k elements, 2 s),
  so no page structure can make parsing slow or memory-hungry (the pre-scan stays as a first filter, with the
  browser's comment rules); only the outermost <main>/<article> sections are extracted; profile check uses real
  (canonical) paths; aligned token buffer; failed atomic writes leave no temp files.
- For 0.1.1 (shared PCs only): when the data folder is outside the user profile, check the owner of every file and
  folder inside it (not just the folder itself and the engine files), so items another Windows account planted
  before the folder was locked are refused.
- Low, for 0.1.1: verify the engine's port belongs to the started process before sending the key (another local
  account racing for the port would make the engine fail to start, which is detected, but a check would be
  stricter); watch the engine after Ready and report if it stops.
- Residual risks (documented, no simple fix): engine downloads trust llama.cpp's GitHub releases (the fingerprint
  comes from the same place); a malicious model file is the strongest remaining route for user-added models;
  `latest.json` itself is unsigned (someone with repo write access could point "latest" at an older signed
  release: delete releases with known vulnerabilities); Windows/WebView2 crash dumps follow Windows' diagnostic
  settings; web pages can detect that an engine is running on localhost (but can't use it).
- Remaining low-priority: build unsigned and sign in a separate CI step (so dependency build scripts never see
  the signing key); "verify my models" for files downloaded before checksums existed; optionally re-verify the
  engine files at start (today: keep the data folder where only you can write).
- Code signing for the installer (removes the SmartScreen warning). Needs a paid certificate (~€100–400/year)
  or a free option for open-source projects (e.g. SignPath Foundation); revisit when distributing widely.

### Experimental engine builds
- ROCm (AMD), SYCL and OpenVINO (Intel) are offered but never recommended automatically.
- **To do:** benchmark them against Vulkan on the same model (tokens/second, load time, stability). Promote any
  that are clearly better and reliable to "recommended" for that hardware.
- Option: hide experimental builds behind a "Show advanced options" switch.

### Release / distribution
- ✅ Cloud build: `.github/workflows/release.yml` builds the installer on GitHub's Windows runners when a
  version tag is pushed, so developer PCs don't need Rust, Build Tools or the Windows SDK to release.
- Test the installer on a clean PC (also one without WebView2, e.g. an older Windows 10).
- Windows may keep showing an old icon for pinned/desktop shortcuts after an update (icon cache).
- ✅ In-app updates (Settings → Updates): Tauri updater + GitHub Releases, signature-verified, optional
  check at start-up (off by default). **Pending:** set the repository in `tauri.conf.json`
  (`OWNER/REPO` placeholder), add the `TAURI_SIGNING_PRIVATE_KEY` secret, publish the first release, and
  test a real update end to end (install vN, publish vN+1, update from the app).
- App uninstall must also remove `%APPDATA%\Lychnos\location.json` and offer to delete the data folder.
- Code signing (otherwise Windows SmartScreen warns on first run).
- Update check for the app itself and for engine builds.

### Web search follow-ups
- DuckDuckGo's no-key HTML endpoint is scraped; if they change their page or show a human check, search
  breaks. Brave (API key) and SearXNG (own server) are the fallbacks; consider bundling an easy SearXNG option.
- Pages that need JavaScript to show content return little text.
- Accuracy: when the model only sees search **snippets** it may embellish details. Nudge it to open
  (`read_page`) at least one source before stating specifics, and to say when it only saw snippets.
- Past turns' web results are not resent to the model in later messages (only the final answers are), to save context.

### Custom models
- ✅ **Add from a Hugging Face link** (Setup → Model): lists the repo's GGUF files with size, fit and a
  recommended size; license shown; download with checksum verification and GGUF header check; same memory and
  context safeguards. Stored as `models/<id>.gguf` + `models/<id>.json`. Gated repos and obsolete ARM-only
  formats (Q4_0_4_4…) are explained/hidden.
- Not yet: **import a .gguf file** already on the PC; models **split into several files** (`-00001-of-0000N`);
  repositories that need a Hugging Face login (gated); vision projector files (`mmproj`) for image input
  (phase 2).

### Smaller improvements
- Search across chats.
- Show tokens/second after each answer.
