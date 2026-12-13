# AGENTS.md — LMDepot

Guidance for AI agents working in this repository.

## Project summary

Cross-platform **self-hosted Web UI & multi-machine agent** (single Rust binary with embedded React frontend + Docker image) that discovers AI models from **LM Studio**, **Hugging Face Hub cache**, **oMLX**, **Ollama**, **Jan**, **mlx-serve**, and **custom folders**, backs them up to external drives/NAS, and supports sync, restore, delete, offload, and multi-machine LAN scanning.

## Architecture

```
src/                  React + TypeScript Web UI (pages, components, api/client.ts)
server/src/
  adapters/           Source scanners (lmstudio, huggingface_cache, omlx, ollama, jan, mlx_serve, custom_dirs)
  core/
    operations/       backup, sync, restore, delete, offload, batch
    copy_engine.rs    File copy (atomic temp rename, inline SHA-256), symlinks, hashing
    scanner.rs        Local scan + persist to SQLite
    remote_agent.rs   HTTP client for scanning remote LMDepot machines over LAN/Tailscale
    drive_monitor.rs  Mount detection, backup path layout
    process_check.rs  Per-provider running process detection
  db/                 SQLite schema (WAL + foreign keys) + queries
  lib.rs              Axum HTTP API, SSE (/api/events), embedded frontend (rust-embed)
  main.rs             CLI entrypoint (--host, --port, --data-dir, --token)
  types.rs            Shared serde types
Dockerfile            Multi-stage Node + Rust build for Linux/Proxmox
docker-compose.yml    Example Proxmox/Linux deployment
```

## Key conventions

- **Rust backend owns all file I/O** — UI calls `/api/*` REST endpoints and receives live job updates via Server-Sent Events (`/api/events`).
- **Single-binary deployment** — `dist/` is embedded into the `lmdepot` binary via `rust-embed`. Run natively on macOS/Windows (full SSD/symlink/process support) or in Docker on Linux/Proxmox.
- **Multi-machine scanning** — Any `lmdepot` instance exposes `/api/health` and `/api/models/rescan?local_only=true`, so one Web UI can scan macOS, Linux, and Windows machines over LAN/Tailscale.
- **Adapter pattern** for new model sources — implement `SourceAdapter` in `server/src/adapters/`, register in `AdapterRegistry`.
- **Model identity** — local IDs like `lmstudio:author/model`, `hf:org/repo`, `ollama:llama3_latest`, `mlx_serve:org/model`, `custom:name`; remote models are prefixed `@{machine_id}:...`.
- **Backup layout** on drives: `{drive_root}/{source_dir}/...` plus `model.manifest.json` per model.
- **Offload** = copy to drive + remove source + symlink/junction at original path (blocked for Ollama due to shared blob store; HF cleans up unreferenced blobs).

## Commands

```bash
npm install
npm run build                          # builds dist/ (required before release Rust build)
npm run dev                            # Vite dev server (proxies /api -> 127.0.0.1:7842)
cd server && cargo run                 # starts server on http://127.0.0.1:7842
cd server && cargo test                # Rust unit + integration tests
docker compose up --build -d           # build and run Docker container on port 7842
```

## Safety rules (do not bypass)

- Destructive ops check if the model's own provider app is running when `warn_if_app_running` is enabled.
- Never `remove_dir_all` `~/.ollama/models` — Ollama delete removes only the target manifest and unreferenced blobs; Ollama offload is disabled.
- Verify drive is mounted before backup/sync/offload/reverse_offload.
- Bulk ops (`backup_all`, `sync_all`, `restore_all`) operate on local models only and skip offloaded models.
