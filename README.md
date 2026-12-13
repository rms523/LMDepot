# LMDepot

Cross-platform **self-hosted Web UI & multi-machine agent** (single Rust binary with embedded React frontend + Docker image) for discovering, backing up, syncing, restoring, and offloading local AI models across **macOS, Linux, and Windows**.

## Screenshots

### Dashboard

![LMDepot dashboard](assets/screenshots/dashboard.png)

### Models

![Models list with backup status](assets/screenshots/models.png)

### Backup drives

![Backup drives — import, restore, and bulk actions](assets/screenshots/backup-drives.png)

## Features

- **Discover models** from:
  - **LM Studio** (`~/.lmstudio/models`, `~/.cache/lm-studio/models`, or `~/.lmstudio-home-pointer`)
  - **Hugging Face Hub cache** (`~/.cache/huggingface/hub`, `HF_HUB_CACHE`, or `HF_HOME`)
  - **oMLX** (`~/.omlx/models`, `~/.omlx/settings.json`, or `OMLX_MODEL_DIR`)
  - **Ollama** (`~/.ollama/models`, `/usr/share/ollama/.ollama/models`, or `OLLAMA_MODELS` — all registries including `registry.ollama.ai`, `hf.co`, `ghcr.io`)
  - **Jan** (OS-specific Jan `data/` folders or `JAN_DATA_DIR`)
  - **mlx-serve** (`~/.mlx-serve/models`, `~/.mlx-serve`, `MLX_SERVE_MODELS_DIR`, or `MLX_SERVE_HOME`)
  - **Custom model folders** — add any extra directories (`~/models`, `llama.cpp`, `ModelScope`, `GPT4All`, etc.) in Settings
- **Multi-machine LAN / Tailscale scanning** — connect multiple macOS, Linux (Proxmox/Docker), and Windows machines running `lmdepot` and view all models in one Web UI
- **Register multiple backup drives** (external SSDs, NAS mounts, etc.) with a built-in web folder picker
- **Backup & Sync** — atomic temp-file copy, reusable buffers, optional inline SHA-256 verification, and `model.manifest.json`
- **Batch operations** — Backup all, Sync all, Import from drive, and Restore all (for migrating to a new machine)
- **Offload & Reverse Offload** — move models to external storage and leave a symlink/junction at the original path so apps keep working (including automatic HF unreferenced blob cleanup)
- **Safe Delete** — remove from source only, backup only, or both; Ollama delete removes only the targeted manifest and unreferenced blobs without touching other Ollama models
- **Live Job Progress** — real-time progress streamed over Server-Sent Events (`/api/events`)

## Stack

- **Rust + Axum** single binary with embedded React frontend (`rust-embed`)
- **React + TypeScript + Vite** Web UI
- **SQLite** (WAL mode + foreign keys) for model inventory, machines, drives, and job history
- **Docker** multi-stage image for Linux / Proxmox homelab deployments

## Quick Start

### Option 1: Native Single Binary (Recommended for macOS & Windows)

Running natively gives full external SSD speed, `/Volumes` hot-plug detection, offload symlinks, and host running-app detection.

**Prerequisites:** [Node.js](https://nodejs.org/) 20+ and [Rust](https://www.rust-lang.org/tools/install)

```bash
npm install && npm run build
cd server && cargo build --release
./target/release/lmdepot --host 0.0.0.0 --port 7842
```

Open **http://localhost:7842** in your browser.

> **Tip (macOS VMs / VirtioFS):** If building inside a shared folder mount, set `CARGO_TARGET_DIR=/tmp/lmdepot-target cargo build --release`.

### Option 2: Docker (Recommended for Linux / Proxmox)

Edit [docker-compose.yml](docker-compose.yml) to mount your host model directories and backup drives, then run:

```bash
docker compose up --build -d
```

Open **http://\<server-ip\>:7842** from any browser on your LAN.

### CLI Options & Environment Variables

| Flag | Environment Variable | Default | Description |
|------|----------------------|---------|-------------|
| `--host` | `LMDEPOT_HOST` | `127.0.0.1` | Bind address (`0.0.0.0` for LAN / Docker) |
| `--port` | `LMDEPOT_PORT` | `7842` | HTTP port |
| `--data-dir` | `LMDEPOT_DATA_DIR` | OS local data dir | Directory storing `lmdepot.db` |
| `--token` | `LMDEPOT_TOKEN` | *(none)* | Optional Bearer token protecting `/api/*` |

## Multi-Machine Scanning (macOS + Linux / Proxmox + Windows)

Every `lmdepot` instance exposes the same HTTP API (`/api/health`, `/api/models/rescan?local_only=true`):

1. Run `lmdepot --host 0.0.0.0 --port 7842` (or Docker) on each remote machine (optionally with `--token <secret>`).
2. In your primary LMDepot Web UI, open **Machines** → **Add remote machine**, enter its LAN/Tailscale URL (e.g. `http://192.168.1.50:7842`), and click **Scan**.
3. Remote models appear alongside local models on the **Models** page with machine badges and filtering.

## Development

```bash
# Terminal 1: Rust backend on http://127.0.0.1:7842
cd server && cargo run

# Terminal 2: Vite dev server (proxies /api -> 127.0.0.1:7842)
npm install && npm run dev
```

## Tests

```bash
cd server && cargo test
npm run build
```

## Default Model Paths

| Source | Default location |
|--------|------------------|
| LM Studio | `~/.lmstudio/models` or `~/.cache/lm-studio/models` (or `~/.lmstudio-home-pointer`) |
| Hugging Face | `~/.cache/huggingface/hub` (or `HF_HUB_CACHE` / `HF_HOME`) |
| oMLX | `~/.omlx/models` (or `~/.omlx/settings.json` / `OMLX_MODEL_DIR`) |
| Ollama | `~/.ollama/models` or `/usr/share/ollama/.ollama/models` (or `OLLAMA_MODELS`) |
| Jan | OS app data `Jan/data` (`llamacpp/models/`, `mlx/models/`) or `JAN_DATA_DIR` |
| mlx-serve | `~/.mlx-serve/models` or `~/.mlx-serve` (or `MLX_SERVE_MODELS_DIR` / `MLX_SERVE_HOME`) |
| Custom | Any folders added under **Settings → Custom model folders** (`~` supported) |

## Backup Layout on External Drives

```text
/Volumes/MyDrive/LMDepot/
  lmstudio/author/Model-Name/model.manifest.json
  hf/org/Model-Name/model.manifest.json
  omlx/org/Model-Name/model.manifest.json
  ollama/model_tag/model.manifest.json
  jan/org/Model-Name/model.manifest.json
  mlx-serve/org/Model-Name/model.manifest.json
  custom/Model-Name/model.manifest.json
```

## Safety Notes

- Destructive operations (delete/offload) check whether the model's own provider app is running when enabled in Settings.
- **Ollama**: Source delete removes only the selected model's manifest and unreferenced blobs; individual Ollama model offload is disabled because Ollama shares a content-addressed blob store.
- **Hugging Face**: Deleting or offloading a snapshot also cleans up unreferenced files in `blobs/` so local disk space is reclaimed.
- Unplugging a drive mid-job fails cleanly without leaving half-written files behind (atomic `.lmdepot.tmp` rename).

## License

MIT
