# Lychnos

A private AI assistant that runs **entirely on your own PC**, as a normal desktop app.
Chats, files and models never leave the computer: no cloud service, no account, no telemetry.

> *Quaere verum.* (Latin: "Seek the truth.")

**[⬇ Download Lychnos for Windows](https://github.com/Pereira3/Lychnos/releases/latest)** (see [Install](#install))

**The name:** *lychnos* (λύχνος) is Greek for "lamp". Diogenes of Sinope walked through Athens in broad
daylight carrying a lamp, "looking for an honest man". Lychnos is that lamp: you bring it your questions, it
searches for answers, and it does so on your own machine, depending on no one.

---

## User guide

### Requirements

- Windows 10 or 11, 64-bit. No administrator rights needed.
- At least 16 GB of RAM recommended (8 GB works with the smallest model).
- Free disk space for the model you choose: 3–20 GB.
- Internet only during setup (to download the AI engine and a model). After that Lychnos works offline.
- A graphics card is optional. NVIDIA, AMD and Intel GPUs (including built-in ones) are used when present.

### Install

1. **Download** the installer from the latest release:
   **[github.com/Pereira3/Lychnos/releases/latest](https://github.com/Pereira3/Lychnos/releases/latest)**.
   Under **Assets**, click **`Lychnos_<version>_x64-setup.exe`** (about 3 MB). The other files listed there
   (`.sig`, `latest.json`, source code) are for automatic updates and developers; you don't need them.
2. **Run** the downloaded file. It installs for your user only; no administrator rights are needed.
3. If Windows shows *"Windows protected your PC"*, click **More info → Run anyway**. This appears because
   the app is not code-signed yet.
4. On the last page, tick **Create desktop shortcut** if you want one. Lychnos is also in the Start Menu.

From then on, new versions install from inside the app (**Settings → Updates**); you don't need to download
the installer again.

Lychnos uses Microsoft Edge WebView2 to draw its window, which is already part of Windows 11 and up-to-date
Windows 10; the installer adds it only if it is missing.

### First start

1. **Choose the data folder.** The default (`%LOCALAPPDATA%\LychnosData`) is fine for most people. If you pick
   another place, Lychnos creates its own `LychnosData` folder inside it. Avoid OneDrive or other synced
   folders, or your chats would be uploaded to the cloud.
2. **Setup → AI engine:** click **Install recommended**. Lychnos detects your hardware and picks the right
   build: CUDA for NVIDIA cards, Vulkan for AMD and Intel graphics, CPU otherwise. If that build does not work
   on your PC, it tries the next best one automatically.
3. **Setup → Model:** pick a model and click **Download**. The colored dot shows how well it fits your PC
   (green = fits, amber = tight, red = too big) and one is marked **Recommended**. Downloads can be cancelled
   and resume where they stopped.
4. The AI starts by itself. The chat unlocks only when the model is loaded **and** has answered a test question.

### Everyday use

- **Chat:** type and press Enter (Shift+Enter for a new line). **Stop** interrupts an answer.
- **Chats list:** rename ✎, export as Markdown ⤓, delete ✕.
- **Start / Stop** (top right): the AI uses a lot of memory while running; stop it to free memory.
  Your chats and models are kept.
- **Setup:** switch engine or model, download more models, delete the ones you don't use.
- **Settings:** data folders with their size (**Open** / **Delete all**), web search, context size, autostart.

### Using another model (from Hugging Face)

Besides the built-in list, you can add almost any model published in **GGUF** format on Hugging Face:

1. Find the model on [huggingface.co](https://huggingface.co). Look for repositories whose name ends in
   **GGUF** (publishers such as *bartowski*, *unsloth* or *ggml-org* convert most popular models).
2. Copy the page's link, e.g. `https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF`.
3. **Setup → Model → Add another model from Hugging Face**: paste it and click **Look up**.
4. Lychnos lists the available sizes with how well each fits your PC and marks one **Recommended**
   (usually *Q4_K_M*, a good balance of quality and size). Click **Add & download**.

The model then appears in your list ("Added by you") and works like the built-in ones: download progress and
resume, fingerprint verification, memory and context safeguards. **Remove** takes it off the list and deletes it.

Not supported yet: models that require logging in to Hugging Face (e.g. Meta's own Llama repositories; use a
GGUF copy by another publisher instead), and very large models split into several files.
Each model has its own license, shown when you look it up.

### Web search (optional)

Off by default. The **🌐 Web** button next to the chat input turns it on. The AI can then search the internet
and read pages when a question needs current information. Every search and page it opens is listed above its
answer, with the links, so you always see what it did.

Search provider (Settings → Web search): **DuckDuckGo** (default, no account), **Brave Search** (needs your own
API key) or **SearXNG** (your own search server, the most private option).

### Updating

**Settings → Updates → Check for updates.** If a new version is available, click **Update now**: Lychnos
downloads it from the official GitHub releases, verifies its digital signature (so a tampered file is
rejected), installs it and restarts. Your chats, models and settings are kept.
You can also let Lychnos check automatically at start-up (off by default).

### Uninstall

Windows Settings → Apps → Installed apps → **Lychnos** → Uninstall. The uninstaller **asks whether to also delete
your data** (chats, downloaded models, settings):
- **Yes:** everything in your current data folder is deleted (chats, models, engines, settings, logs), plus the
  window's cache. A data folder you used earlier and then switched away from is left as it was.
- **No:** your data is kept, so a later reinstall finds your chats and models. **Choose No when you're
  reinstalling or upgrading** by running a newer installer.

(Ticking the uninstaller's *Delete the application data* box also means "delete everything".)
Updates from **Settings → Updates** never ask and never delete anything. Only folders and files Lychnos created
are deleted; anything else you put in the data folder is left alone, and folders that are links to other places
(e.g. a models folder shared with another app) are unlinked, never emptied.

You can also do it from inside the app: **Settings → Remove Lychnos → Delete all data and uninstall**, or delete
only some data in **Settings → Your data** (**Delete all** next to chats, models, …).

Closing Lychnos always stops the AI and frees its memory. This is enforced by Windows itself, so it also
happens if Lychnos crashes or is ended from Task Manager.

---

## Privacy and security

### What never leaves your PC

- Your chats, questions and the AI's answers.
- Files you give it, models, settings.
- The AI runs locally; there is no account, no analytics, no telemetry, no "phone home".

### When Lychnos uses the internet, and what is sent

| When | To whom | What they can see |
|---|---|---|
| Installing an engine (you click) | GitHub (llama.cpp releases) | Your IP address and which build you downloaded |
| Downloading or adding a model (you click) | Hugging Face | Your IP address and which model you looked up or downloaded |
| Web search, only when **🌐 Web** is on | The search provider (DuckDuckGo by default) | The **search words** the AI chose, and your IP address |
| The AI opens a page, only when **🌐 Web** is on | That website | Your IP address and that you visited the page, like a normal browser visit |
| Checking for updates (you click, or at start-up if you enabled it) | GitHub | Your IP address and that you checked for a Lychnos update |
| Installing Lychnos, only if WebView2 is missing (rare: it's part of Windows 11) | Microsoft | A normal WebView2 download |

All of these requests (except page visits and WebView2) identify themselves as `Lychnos/<version>`, so GitHub,
Hugging Face and the search provider can tell the request comes from Lychnos. Page visits use a normal browser
identification.

Your conversation itself is not sent: the search provider only sees the short query the AI writes, and
websites only see a normal visit.

Things to be aware of with web search on:
- **The query can still be revealing.** If you ask about something private, the search words the AI picks may
  reflect it. Turn web search off for sensitive conversations (it is off by default).
- **The AI can only open pages from its search results or links you wrote.** A web page can't make it "visit" an
  address of its own choosing, which could otherwise be used to smuggle your conversation out inside a link.
- **Web pages can contain misleading or manipulative text ("prompt injection").** Lychnos defends in layers:
  - **The AI only sees what you would see.** Text hidden on the page (invisible styles, zero-size fonts,
    off-screen or `hidden` elements, comments) and invisible Unicode characters (zero-width characters,
    "ASCII smuggling", reversed-text controls) are removed before the AI reads the page.
  - **Web text is fenced.** Every page and search result reaches the AI between unguessable markers, labelled as
    untrusted information that must not be obeyed.
  - **The AI can only read.** No clicking, logging in or filling forms, and no access to your files. It can only
    open pages from its search results or links you wrote, and searches never follow redirects (search
    shortcuts such as DuckDuckGo "!bangs" are removed), so a page can't make it send your conversation to a site
    of its choosing. A manipulated AI could still let small hints slip into the search words it writes or into
    which listed page it opens, which is one more reason to keep web search off for sensitive conversations.

  No filter makes web text completely safe for an AI, so still check important facts against the sources listed
  above each answer.
- **Only public websites can be opened.** Addresses on your PC or local/company network (localhost,
  192.168.x.x, 10.x.x.x, intranet names, and names that secretly point to such addresses) are refused at
  connection time, including after redirects, so a web page cannot trick the AI into reading internal systems.

### Security notes

- The AI engine only listens on `127.0.0.1` (this PC) on a random port; other computers cannot reach it.
  It also requires a random access key that changes every time it starts and that only Lychnos knows, so
  other programs on the PC, or a website open in your browser, cannot use it.
- Downloads use HTTPS from the official sources (GitHub releases of llama.cpp, Hugging Face), and every engine
  and model file is checked against the SHA-256 fingerprint the source publishes; a file without a published
  fingerprint is not used at all. A damaged or altered file is deleted.
- The AI engine's program files are kept in your data folder (`engines\`) and run from there. The default data
  folder is inside your user profile, which only you can access. If you choose a folder elsewhere (e.g. on
  `D:\`), Lychnos locks it to your Windows account every time it starts, refuses a folder that another account
  created, and only runs engine files your account owns, so other accounts on the PC can't read your chats or
  slip in their own program. Network folders are refused.
- The engine ignores any `LLAMA_*` / `GGML_*` settings made on the PC for other llama.cpp programs, so they can't
  silently reconfigure it.
- Models are `.gguf` data files, not programs, and are checked before use. The built-in models are pinned to an
  exact version and fingerprint, and models you add are pinned when you add them. Like any file format, though,
  a deliberately malformed model could target bugs in the engine that reads it: add models only from publishers
  you trust. To get a newer engine, remove it in Setup and install it again (Lychnos always downloads the latest
  llama.cpp release).
- AI answers are shown with formatting only: scripts, forms, buttons and styling from model output or web
  pages are stripped, and the window can't be navigated to an outside site (links open in your browser).
- Chats are stored as plain files in your data folder, readable by anyone who can log in to your Windows
  account. Use Windows' own protections (account password, BitLocker) as you would for any document. The same
  applies to a Brave Search API key, which is stored in `settings.json`.
- App updates are signed: Lychnos only installs an update whose signature matches the key built into it.
- Known gap, tracked in [ROADMAP.md](ROADMAP.md): the installer is not code-signed with a paid certificate,
  hence the SmartScreen warning on first install.

If you ask a model where it runs, it may claim to be "in the cloud". Models guess from their training data;
the answers are really computed on your PC.

---

## Where your data is

Everything is inside the data folder, one subfolder per type. Each can be opened or wiped from **Settings**.

```
LychnosData\
  chats\      one folder per chat: chat.json (+ chat.md when exported)
  images\     generated images (planned)
  uploads\    files given to the AI (planned)
  models\     downloaded models (.gguf)
  engines\    AI engine builds (llama.cpp)
  logs\       engine.log: the engine's technical log (stays on this PC; detail depends on the llama.cpp version)
  settings.json
  .lychnos    marks this as Lychnos's data folder (nothing is ever deleted from an unmarked folder)
```

Outside it there is only:
- `%APPDATA%\Lychnos\location.json`: where the data folder is.
- `%LOCALAPPDATA%\com.lychnos.app\`: the window's own cache (WebView2).

Both are removed when you choose to delete your data while uninstalling.

The program itself is installed in `%LOCALAPPDATA%\Lychnos`. Data is deliberately kept in a separate folder
(the app refuses to use its own program folder), so uninstalling the program alone never deletes chats or
models; the uninstaller asks first.

---

## For developers

This folder is the **source code**. People who just want to use Lychnos only need the installer, not this folder.

### Status

Engine install and recommendation, model download (built-in list or any Hugging Face GGUF link), memory and
context safeguards, start/stop, streaming chat with saved history, optional web search with prompt-injection
defences, signed in-app updates. See [ROADMAP.md](ROADMAP.md) for what's next and the open items.

### Building

Requirements (Windows, only for building): [Rust](https://rustup.rs), Visual Studio 2022 Build Tools with the
C++ workload (includes the Windows SDK), Node.js (only for the Tauri CLI).

```
npm install          # Tauri CLI + UI libraries
npm run dev          # run the app in development mode
npm run build        # build the installer → src-tauri/target/release/bundle/nsis/
cd src-tauri && cargo test --lib   # unit tests
```

### Seeing the first-run experience again

Start Lychnos with `--first-run-preview` to see exactly what a new user sees (welcome screen, empty Setup)
without touching your real setup:

```
& "$env:LOCALAPPDATA\Lychnos\lychnos.exe" --first-run-preview     # installed app (PowerShell)
npm run dev -- -- --first-run-preview                               # development build
```

An orange banner marks preview mode. It doesn't change your normal setup: it uses its own temporary pointer
file, settings changes last only for that window, and deleting is disabled. Chats you send and models you
download in preview are saved in the folder you pick, though. On the welcome screen, keep the suggested folder to
reuse your existing engine and models (no downloads), or pick another folder to see a completely empty Setup.

### Releasing a new version

See **[docs/RELEASING.md](docs/RELEASING.md)** for the step-by-step guide (one-time setup, publishing a
version, the update key, developing on another PC). In short: pushing code changes nothing for users; pushing a
version tag builds a signed installer in the cloud as a draft release, and publishing it makes it available
through **Settings → Updates**.

The icon is drawn by `src-tauri/icons/draw-lantern.ps1`; regenerate with
`.\src-tauri\icons\draw-lantern.ps1 -Out <full path>\src-tauri\icons\source.png` then `npx tauri icon src-tauri\icons\source.png`.

### Project layout

```
ui/                    the interface (plain HTML/CSS/JS, no build step)
  vendor/              marked (Markdown) and DOMPurify, bundled so nothing loads from the internet
src-tauri/
  src/
    lib.rs             app state, the commands the UI calls, updates
    hardware.rs        CPU / RAM / GPU detection (DXGI)
    engine.rs          engine builds, recommendation, install from llama.cpp releases
    models.rs          model catalog (built-in + added by the user), fit rules, downloads
    hf.rs              "add a model from a Hugging Face link": parse link, list GGUF files, fit
    gguf.rs            reads a model file's header (layers, context limit, …)
    untrusted.rs       prompt-injection defences: hidden-content and invisible-character removal, fencing
    context.rs         context-size memory estimates and start-up memory safeguards
    server.rs          runs llama-server in the background; Stopped → Loading → Testing → Ready
    chats.rs           chat files, streaming answers, tool-use loop
    web.rs             web search providers and page reading
    download.rs        resumable downloads with progress
    paths.rs           data folder layout, .lychnos marker, safe deletion
    settings.rs        settings.json
  resources/models.json  model catalog (edit to add models)
  icons/draw-lantern.ps1 draws the app icon
  windows/hooks.nsh    uninstaller question: keep or delete the user's data
  tauri.conf.json      app config (incl. updater public key and release URL)
scripts/build.mjs      local installer build (signs for updates when the key is present)
.github/workflows/     cloud build + GitHub Release on version tags
```

---

## License

Lychnos is free software under the [MIT License](LICENSE): anyone may use, copy, modify and share it, including
commercially, as long as the copyright notice is kept. It comes with no warranty.

It builds on open-source projects listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): Tauri, llama.cpp
(downloaded at runtime), marked and DOMPurify. AI models are downloaded from Hugging Face and each has its own
license, shown in the Setup tab (for example, Gemma models use Google's Gemma Terms of Use).
