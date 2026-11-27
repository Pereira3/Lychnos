# Local AI

Run a private ChatGPT-style assistant **entirely on your own Windows PC**. After setup, your chats and the
AI model never leave the computer: no cloud service, no account, and it works without internet.

Everything is installed by one menu, runs in an isolated environment, and can be removed completely.

## What's inside

| Component | What it is | Role here |
|---|---|---|
| **llama.cpp** | Open-source engine that runs AI language models efficiently on normal CPUs and GPUs | The "brain": loads the model and generates the answers |
| **Open WebUI** | Open-source chat interface, similar to ChatGPT, that runs in your browser | The chat screen at http://localhost:3000 (chats, history, file uploads) |
| **Model (GGUF file)** | The AI itself, e.g. Qwen3 or gpt-oss, downloaded once from Hugging Face | Chosen automatically by Setup to fit your PC's memory |
| **Docker** | Runs each program in its own container | Keeps llama.cpp and Open WebUI isolated and easy to update |
| **WSL** | Windows Subsystem for Linux, Microsoft's built-in Linux support | Hosts a dedicated Linux environment called `local-ai` that contains all of the above |

No Docker Desktop is needed: Docker runs inside the `local-ai` WSL environment.

## Requirements

- Windows 10/11 (64-bit), with administrator rights the first time if WSL isn't installed yet
- 16 GB RAM or more recommended; an NVIDIA GPU is used automatically if present
- Free disk space: about 10 GB, plus the model (3-20 GB)
- Internet during Setup (to download Ubuntu, Docker, the programs and the model)

## Getting started

1. Double-click **`Local AI.cmd`**.
2. Choose **3) Setup**. It detects your hardware, recommends a model, installs everything and downloads
   the model with a progress bar. If WSL has to be installed first, Windows asks for a restart; afterwards
   open the menu and choose Setup again.
3. Setup ends with a green **READY** (or a red message explaining what to do). The chat opens in your browser.

## The menu

The top line shows the current status: not installed, setup not complete, running, or stopped.

| Option | What it does |
|---|---|
| **1 Start** | Starts the engine, loads the model, checks it answers a test question, then opens the chat. The chat only opens once the model is really ready. |
| **2 Stop** | Stops everything and frees the memory. Models and chats are kept. |
| **3 Setup** | First installation, continue an unfinished one, or add/change a model (press `[L]` to see options). Safe to run again: finished steps are skipped. |
| **4 Logs** | Opens a window with live technical logs, useful when something seems stuck. |
| **5 Diagnose** | Saves a troubleshooting report to `data\diagnose.txt`. |
| **6 Clear data** | Deletes chats and settings and/or downloaded models, but keeps the installation. Can back up chats to Documents first. |
| **7 Uninstall** | Removes everything this project created (see below), then this folder. |

## Where your data is

| Data | Location |
|---|---|
| Chats, settings, uploaded files | Inside the `local-ai` environment (Docker volume `local-ai_webui-data`) |
| Downloaded models | Inside the `local-ai` environment (Docker volume `local-ai_models`) |
| The environment's virtual disk | `%LOCALAPPDATA%\local-ai\wsl\ext4.vhdx` |
| This PC's settings for the project | `data\` in this folder |

To browse the data while Local AI is running, paste `\\wsl.localhost\local-ai\var\lib\docker\volumes` in
File Explorer. To keep a copy of your chats, use Open WebUI (Settings > Chats > Export) or menu option 6.

Note: if you ask the model where it runs, it may claim to be "in the cloud". Models can't see their
environment and guess from their training data; the answers are computed on this PC.

## Models

- Setup recommends the best model your memory allows (GPU memory with NVIDIA, otherwise RAM).
- Only fully downloaded models appear in the chat's model list; one is loaded at a time.
- Add another model: menu > Setup > `[L]`.
- The catalog is `app\models.json` (`hf` = Hugging Face GGUF repository, optionally `:QUANT`).

## Uninstall

Menu option 7 removes: the `local-ai` environment (Docker, NVIDIA toolkit, models, chats), its virtual
disk, the autostart shortcut, the `.wslconfig` change, and finally this folder. It ends with a checklist.

- If this project installed WSL, it asks whether to remove WSL too (warning you if other Linux
  environments exist). WSL that was already on the PC is never touched.
- It can **keep a copy of the downloaded models** in `%USERPROFILE%\local-ai-models`. A later Setup finds
  them there and copies them instead of downloading again. Delete that folder when you no longer need it.
- Export any chats you want to keep first; uninstalling deletes them permanently.

## Moving to another PC

Copy `Local AI.cmd`, `README.md` and the `app\` folder (not `data\`, which belongs to this PC), then
choose Setup in the menu. To skip the model download, also copy your `local-ai-models` folder into the
new PC's user folder (`C:\Users\<name>\local-ai-models`).

## Folder layout

```
Local AI.cmd    the menu (the only thing you need to open)
README.md
app\            project files (identical on every PC)
  docker\       docker-compose.yml + compose.nvidia.yml (NVIDIA GPU option)
  scripts\      the PowerShell/bash scripts behind the menu
  models.json   model catalog
data\           generated on this PC: settings, state, diagnostics
```

## Technical notes

- OpenAI-compatible API for your own tools: `http://localhost:8081/v1`
- Intel and AMD GPUs currently run on the CPU (OpenVINO for Intel is a possible next step).
