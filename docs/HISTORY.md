# History: what was built, and why

Finished work moved out of [ROADMAP.md](../ROADMAP.md) (which now lists only what is still to do). Kept here
because it records the design and security decisions behind each feature. Newest releases first in the summary.

## Summary

| Version | What |
|---|---|
| 0.1.1 (released 2026-12-06; in-app update from 0.1.0 verified on another PC) | Attachments (files and images) read in an isolated sandbox; model roles (a model per task); creating images (stable-diffusion.cpp) with memory safeguards; coding chats with their own model and instructions; search across chats; tokens/second; model Verify; more security hardening; redesigned chat bar and Setup |
| 0.1.0 | Engine install + recommendation, model download, memory/context safeguards, streaming chat, web search with prompt-injection defences, custom models from Hugging Face, signed in-app updates |

## 0.1.1 interface changes (2026-12-06)
- Chat bar: one box with the message on top and Attach / Code / Image (+ shape) / Web as on-off buttons below;
  on = coloured, the text doesn't change; Stop is a red button.
- Setup, in this order: **Models for each task** (a tile per task), **AI engines** (Text and Image panels side by
  side; builds that aren't installed folded under "Other builds"), **Models** (a card per model, coloured by what it
  is best at, with filters; image models in the same list). One colour per task everywhere (chat purple, coding
  orange, reading images green, creating images pink).
- Coding chats (`</> Code`) also get extra instructions for the model (`CODING_PROMPT` in `chats.rs`): complete
  code in fenced blocks, say which file a change goes in, ask for missing context instead of guessing. The model
  still has no access to the user's files (that is the coding coworker, in the roadmap).

## 0.1.1 pre-release review (2026-12-06)
Independent read-only review of image creation, model roles, the engine-start race fix and the new UI: no
high-severity issues. Fixed:
- Graphics card too small for the image model (`--offload-to-cpu`): the model's files must also fit in the free
  normal memory, or the image is refused up front (before, it could fail only after loading).
- `<lora:…>` tags are removed from image descriptions, and the engine's LoRA folder is the empty work folder, so
  only the model files Lychnos chose are ever loaded.
- Starting the chat model (Start, changing the chat model or engine) now holds the same "one at a time" lock as
  answers and images, so a chat model can't load while an image is planned against the same free memory.
  Changing the model during an answer no longer restarts the engine; the next message loads the right model.
- While an answer or image is being made, deleting chats, models, engines or data folders is refused. A created
  image is added to the chat as saved at that moment (a rename or Code toggle made meanwhile is kept).
- Only the current engine start records its port and key (an older, slower start can't overwrite them).
- Progress markers split between two reads of the engine's output are still found; data folder names in
  Settings say what they hold (created images live with their chat).

Second review (same day, of the whole release and the fixes above): no high-severity issues. Fixed: nested
`<lora:…>` tags (removed until none is left) and an empty embeddings folder for the image engine (`--embd-dir`;
both options verified with a real image); a failed model load, or an engine changed during an answer, is retried
by the next message; changing the data folder is refused while an answer or image is being made; the step count
is read even when it arrives late or cut in half; only the current engine start writes the PID file; "Delete all"
models/engines also clears the task choices; "busy" refusals are shown and mention loading; garbled characters in
a message fixed.


### Memory spike while loading a model on built-in GPUs — measured, not reproduced (2026-12-06)
- **Seen:** 2026-12-04, loading Qwen3 30B-A3B (18.6 GB) with the Vulkan build on an Intel Arc Pro B390 (integrated, 64 GB RAM).
  The PC ran critically low on memory during load; after loading, the engine used ~19 GB and 16 GB was free.
- **Hypothesis:** with an integrated GPU, the model briefly exists twice in RAM (memory-mapped file + GPU copy).
- **Measured 2026-12-06** (same PC and model, llama.cpp build 12977; free memory sampled every 0.3 s during load):

  | Load mode | Context | Peak drop in free RAM | After load | Load time |
  |---|---|---|---|---|
  | default (mmap) | 8K | 21.6–21.8 GB | 18.4–21.7 GB | 12–16 s |
  | `--load-mode none` (no mmap) | 8K | 22.2 GB | 18.4 GB | 18 s |
  | `--load-mode dio` (direct I/O) | 8K | 18.7 GB | 18.6 GB | 9 s |
  | default (mmap) | 40K | 21.0 GB | 20.7 GB | 12 s |
  | `--load-mode dio` | 40K | 21.5 GB | 21.3 GB | 10 s |

  No double copy: peak ≈ steady state in every mode (at most ~3 GB extra, which is Windows' file cache and is
  released on demand). The 2026-12-04 incident was most likely other programs' memory plus a large context, with an
  older engine build. **No change made:** this llama.cpp build no longer has `--no-mmap` (replaced by
  `--load-mode`), and passing the new flag would break older engine builds. `dio` loads fastest; revisit making it
  the default once engine-version detection exists.
- Still in place: the engine only starts when the model + context fit in the memory free at that moment
  (see "Context size safety").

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
  ✅ (0.1.1) **Verify** button per downloaded model (Setup) re-checks the file against its pinned fingerprint;
  a damaged or changed file is deleted and can be downloaded again.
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
- ✅ (0.1.1, shared PCs) When the data folder is outside the user profile, every file and folder of the engine is
  checked for its owner before starting (links inside refused, never followed), and so is the model file; the
  engine's own file search no longer follows links.
- ✅ (0.1.1) Before the session key is sent, Lychnos checks that the program listening on the engine's port is the
  engine it started (Windows TCP table, owner process id), and again before every request to it (each step of an
  answer); `/health` is polled without the key. A watchdog reports
  when the engine stops on its own after "Ready" (crash, out of memory, ended from Task Manager).
- Residual risks (documented, no simple fix): engine downloads trust llama.cpp's GitHub releases (the fingerprint
  comes from the same place); a malicious model file is the strongest remaining route for user-added models;
  `latest.json` itself is unsigned (someone with repo write access could point "latest" at an older signed
  release: delete releases with known vulnerabilities); Windows/WebView2 crash dumps follow Windows' diagnostic
  settings; web pages can detect that an engine is running on localhost (but can't use it).
- Remaining low-priority: build unsigned and sign in a separate CI step (so dependency build scripts never see
  the signing key); optionally re-verify the engine files at start (today: keep the data folder where only you can
  write).
- Code signing for the installer (removes the SmartScreen warning). Needs a paid certificate (~€100–400/year)
  or a free option for open-source projects (e.g. SignPath Foundation); revisit when distributing widely.

### Release / distribution
- ✅ Cloud build: `.github/workflows/release.yml` builds the installer on GitHub's Windows runners when a
  version tag is pushed, so developer PCs don't need Rust, Build Tools or the Windows SDK to release.
- Test the installer on a clean PC (also one without WebView2, e.g. an older Windows 10).
- Windows may keep showing an old icon for pinned/desktop shortcuts after an update (icon cache).
- ✅ In-app updates (Settings → Updates): Tauri updater + GitHub Releases, signature-verified, optional
  check at start-up (off by default). Repository set, key in the `release` environment, v0.1.0 published
  (2026-12-04) and verified ("You have the latest version"). **Still to test:** a real update (v0.1.0 → v0.1.1)
  installed from inside the app.
- ✅ Uninstall asks whether to delete the data (handled by `lychnos.exe --remove-data`).
- Code signing (otherwise Windows SmartScreen warns on first run).
- Update check for engine builds (today: remove and reinstall the engine in Setup to get the latest llama.cpp).

### Web search follow-ups
- **DuckDuckGo limits:** Lychnos reads DuckDuckGo's no-key HTML page. DuckDuckGo publishes no limits for it, but
  many searches in a short time from one connection trigger a temporary "human check" (seen during testing after
  dozens of searches in a few minutes). Normal personal use is generally fine; heavy use can be blocked for a
  while, and the page could change or be blocked at any time since it isn't an official API.
  Brave Search (official API, free monthly quota) and SearXNG (own server) are the alternatives today.
- ✅ **Reliability (0.1.1):** searches are reused for 10 minutes (fewer requests, fewer blocks); when DuckDuckGo
  blocks, the chat shows a clear reason and the model is told to say the search failed. **No automatic fallback**
  (decided 2026-12-06): searches only go to the provider the user chose, and a saved Brave key is only used when
  Brave is the chosen provider. A second no-key provider (e.g. Mojeek) only if its terms allow this use.
  Still open: consider bundling an easy SearXNG option.
- Pages that need JavaScript to show content return little text.
- ✅ Accuracy: the model is told to open at least one source before stating specifics and to say when it only
  saw snippets.
- Past turns' web results are not resent to the model in later messages (only the final answers are), to save context.

### Model roles: specialised models per kind of task — built 2026-12-06
- Setup → "Models for each task": a model per role, each with its own "Best for this PC" recommendation
  (catalog `coding_score` / `vision_score`, [GPU, CPU]) and the usual fit indicator:
  - **Chat**: ordinary chats (`settings.model`).
  - **Coding**: chats with "</> Code" turned on (a per-chat flag, `chat.coding`). Unset = the chat model.
    Catalog: Qwen2.5-Coder 7B / 14B and Qwen3-Coder 30B-A3B (pinned), plus gpt-oss 20B.
  - **Reading images**: chats with images. Unset = the chat model if it can see images.
  - **Creating images**: messages sent with "🎨 Image" on (phase 3).
- Before each message Lychnos picks the model (`model_for` in `lib.rs`): images (new or earlier in the chat) →
  the image model; coding chat → the coding model; otherwise the chat model. If another model is loaded it is
  switched first (the full start path: same file checks and memory safeguard), and the chat shows
  "Loading … (the chat model)…". New images with no image model are refused with a pointer to Setup (the message
  is given back); earlier images without one are described in words.
- Each model card says what it is **best at** (Chat / Coding / Reading images, from the catalog scores and image
  support), with filter buttons above the list and plain descriptions of what each model is good for.
- Only one model is loaded at a time, so alternating between an image chat and a text chat reloads each time.
- Tested end to end: text chat on Qwen3 30B → image message switched to a vision model, which read the image →
  follow-up stayed on it → new text chat switched back.

### Creating images (phase 3) — built 2026-12-06
- Engine: stable-diffusion.cpp's `sd-cli.exe` (GitHub `leejet/stable-diffusion.cpp`), builds CUDA 12 / Vulkan / CPU /
  ROCm (experimental), installed like llama.cpp: newest release containing the build, SHA-256 from GitHub, tested
  with `--list-devices`. Recommended the same way as the chat engine (`engine::recommend_image`).
- `sd-cli` makes one image and exits: no server, no network port, no key. The description goes in a file
  (`--prompt-file`), not on the command line (which other programs can read). `SD_*`/`GGML_*`/`LLAMA_*` environment
  variables are removed. The process is tied to Lychnos's lifetime (job object), Stop kills it.
- Models (`resources/image_models.json`), every file pinned (repository version + SHA-256), each file passed with a
  fixed option (`--model`, `--diffusion-model`, `--vae`, `--llm` only):
  - **Z-Image Turbo** (Apache-2.0): Q4_K diffusion model (leejet) + Qwen3 4B text encoder (unsloth, the same file as
    the Qwen3 4B chat model) + FLUX VAE (Comfy-Org's ungated copy; the black-forest-labs original needs a login).
    8 steps, CFG 1.
  - **Stable Diffusion 1.5** (CreativeML OpenRAIL-M): small, for PCs without a usable GPU. 20 steps, CFG 7, euler_a.
- Chat: "🎨 Image" turns the message into the image's description, with Square / Wide / Tall. The chat model is
  unloaded first (both rarely fit in memory); turning 🎨 Image off loads it again. Progress shows the steps.
- The created PNG is stored like an attached image: re-encoded by the isolated file reader (sandbox), saved in the
  chat's folder, shown large in the chat; click opens it in the PC's viewer. The chat model is told an image was
  created (it never receives the picture), and created images don't count as "a chat with images" for model roles.
- Leftover work folders (`images/work-*`) are removed at start-up.
- Measured on the dev PC (Core Ultra X7 368H, Intel Arc Pro B390 built-in GPU, Vulkan):
  | Model | Backend | Size | Time |
  |---|---|---|---|
  | Z-Image Turbo | Vulkan (built-in GPU) | 1024×1024 | 108–124 s (1024×768: 73 s) |
  | Z-Image Turbo | CPU | 512×512 | 164 s |
  | SD 1.5 | Vulkan | 512×512 | 20 s |
  | SD 1.5 | CPU | 512×512 | 130 s |
  On CPU SD 1.5 is barely faster and much worse, so Z-Image is recommended wherever it fits; SD 1.5 is for PCs
  with little memory.
- Progress: steps are read from either output stream, only between "sampling started" (which gives the step count)
  and "sample completed"; model loading shows bars of the same form and is ignored.
- Only one chat answer or image at a time (`GENERATING` task); Start is refused meanwhile.
- Memory safeguards (like chat models): measured peak use (Z-Image: ~12 GB at 1024 on the built-in GPU, ~7 GB at
  512 on CPU) is in the catalog per size. Before each image, after unloading the chat model, `images::plan` checks
  the memory free now (minus the same reserve for Windows as `context.rs`): full size if it fits, otherwise the
  small size (and the answer says so), otherwise a clear refusal. Graphics cards with too little memory of their own
  get `--offload-to-cpu`. The engine runs in its own Windows job: its own memory is capped at the free RAM (a safety
  net; mapped model files and shared GPU memory aren't counted by Windows here, which is why the check before
  starting is the main protection), and the job ends it on Stop, errors, or Lychnos closing or crashing. Setup warns
  when no image model fits this PC, and turning on 🎨 Image warns when the chosen model is tight or too big.
- Fixed while testing (chat engine, older bug): a stop during engine launch could leave an untracked
  `llama-server` running with the model loaded and the status stuck on "Loading". The start now keeps the engine
  and changes the status only while it is still the current start.
- Later: keep the image model loaded between images (`sd-server`, with the same port/key protections as the chat
  engine) if reloading for each image proves too slow; image editing (Qwen-Image-Edit, Flux Kontext).

### Attachments and images (phase 2) — built 2026-12-06
- **Attach** with the 📎 button, by dropping files on the window, or by pasting an image (e.g. a screenshot).
  Up to 10 per message. Supported: text and code files, PDF, Word (.docx), and images (PNG, JPEG, GIF, WebP, BMP).
  Size limits (raised 2026-12-06): images 100 MB, PDF/Word 300 MB, text files 20 MB (the real limit is the model's context, checked when
  sending). Files are copied to the helper in pieces, never loaded whole into the app's memory.
- **Only the processed result is kept**, in the chat's own folder (`chats/<chat>/files/`), so deleting a chat deletes
  its files: images are scaled to at most 1280 px and saved again as PNG (this drops hidden metadata such as a photo's
  GPS location); documents are kept as the text read from them. Clicking an attachment opens it in the PC's viewer.
- **Isolation:** PDF, Word and image files are only opened by a separate helper process (`lychnos.exe
  --lychnos-worker`), with a 120 s time limit and a 1.5 GB memory limit (Windows job), so a malformed or hostile file
  can't crash or hang the app. ✅ **Sandbox (2026-12-06, `sandbox.rs`):** the helper runs in a Windows AppContainer
  with no capabilities: no network, no access to the user's files (only read/run its own program file and use one
  temporary work folder, deleted afterwards; kept results are fresh copies without sandbox access), low integrity,
  and a job allowing one process. It is created suspended and resumed only once all limits are in place. Tested:
  reading/writing outside its folder, network and starting programs all blocked. **If the sandbox can't be created,
  PDF/Word/image files are refused** (text files still work) — decided 2026-12-06 (safest option). The sandbox's
  Windows profile is removed with the data. Review fixes: a fresh sandbox per file (deleted after), so two helpers
  can't reach each other; results are read without following links, must be plain single-name files, and are
  size-capped; the work folder must be removed or the file is refused; ending a helper waits until it is gone.
  Windows' "no child processes" policy is not used (it breaks a system library's start-up in the sandbox; the job's
  one-process limit already blocks starting programs, verified). The message box notes that attachments are only read, never run, and
  that text in them can try to mislead the AI. Files are recognised by their content, not their name. File paths only come from the
  file dialog or a drop on the window, never from the page.
- **Prompt injection:** document text is fenced as untrusted, like web pages; links inside attachments are never
  added to the pages the AI may open.
- **Vision models:** the model's vision add-on (`mmproj`) is pinned and verified like the model and loaded with it
  (`--mmproj`); its memory is counted at start. Gemma 3 12B and Mistral Small 3.2 gained image support; Qwen3-VL 8B
  and Qwen3-VL 30B-A3B were added. Models added from a Hugging Face link get the repository's add-on automatically.
  Already-downloaded models show **Add image support**. Verified 2026-12-06 with llama.cpp build 12977: a small vision
  model read the text in an image processed by Lychnos, sent exactly as the app sends it.
- **Limits and checks:** sending an image to a model that can't see is refused before anything is saved (the
  message and attachments are given back); a message whose attachments would not fit the context is refused with
  advice; scanned PDFs (pictures only) are refused with a hint to attach the pages as images.
- **Not yet:** spreadsheets (.xlsx), presentations (.pptx), OpenDocument; reading scanned PDFs (would need OCR or
  rendering pages as images); choosing which pages of a long PDF to send; images inside documents.
- Review fixes (2026-12-06): file size checked before reading (a dropped video or disk image is never loaded);
  unsent attachments cleared at every start; sending is all-or-nothing for a message's attachments; a missing image
  no longer breaks a chat; stricter BMP detection; the helper may not start other programs and its error output is
  capped.
- Dependency note: the PDF reader (`pdf-extract` → `lopdf`) pulls in `ttf-parser`, flagged "unmaintained" by RustSec
  (no vulnerability); it only runs inside the isolated helper.

### Custom models
- ✅ **Add from a Hugging Face link** (Setup → Model): lists the repo's GGUF files with size, fit and a
  recommended size; license shown; download with checksum verification and GGUF header check; same memory and
  context safeguards. Stored as `models/<id>.gguf` + `models/<id>.json`. Gated repos and obsolete ARM-only
  formats (Q4_0_4_4…) are explained/hidden.
- Not yet: **import a .gguf file** already on the PC; models **split into several files** (`-00001-of-0000N`);
  repositories that need a Hugging Face login (gated); vision projector files (`mmproj`) for image input
  (phase 2).

### Smaller improvements
- ✅ (0.1.1) Search across chats (box above the chat list; titles and messages, with the matching text shown).
- ✅ (0.1.1) Tokens and tokens/second under each answer (from the engine's own timings; not shown for stopped answers).
