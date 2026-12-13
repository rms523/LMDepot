pub mod adapters;
pub mod core;
pub mod db;
pub mod error;
pub mod types;

use crate::adapters::expand_tilde;
use crate::core::backup_import::{import_from_all_mounted_drives, import_from_drive};
use crate::core::drive_monitor::{count_mounted, enrich_drives, volume_id_for_path};
use crate::core::operations::{backup, batch, delete as op_delete, offload, restore, sync, JobContext};
use crate::core::process_check::check_running_apps;
use crate::core::remote_agent::{check_health, scan_machine_and_persist};
use crate::core::scanner::scan_and_persist;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::types::*;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use rust_embed::Embed;
use serde::Deserialize;
use std::collections::HashMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

#[derive(Embed)]
#[folder = "../dist"]
struct FrontendAssets;

pub struct AppState {
    pub db: Arc<Database>,
    pub events: broadcast::Sender<JobProgressEvent>,
    pub cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub auth_token: Option<String>,
}

impl AppState {
    pub fn new(db: Database, auth_token: Option<String>) -> Arc<Self> {
        let (events, _) = broadcast::channel(256);
        Arc::new(Self {
            db: Arc::new(db),
            events,
            cancel_flags: Arc::new(Mutex::new(HashMap::new())),
            auth_token: auth_token.filter(|t| !t.trim().is_empty()),
        })
    }
}

fn spawn_job<F>(state: &Arc<AppState>, job_id: String, work: F)
where
    F: FnOnce(JobContext) -> AppResult<()> + Send + 'static,
{
    let db = state.db.clone();
    let events = state.events.clone();
    let cancel_flags = state.cancel_flags.clone();
    let flag = Arc::new(AtomicBool::new(false));
    cancel_flags
        .lock()
        .unwrap()
        .insert(job_id.clone(), flag.clone());

    std::thread::spawn(move || {
        let ctx = JobContext {
            db: db.clone(),
            events: events.clone(),
            cancelled: flag,
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(ctx)));
        match &result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("Job {} ended with error: {}", job_id, e),
            Err(_) => tracing::error!("Job {} panicked", job_id),
        }

        let reconcile_ctx = JobContext {
            db: db.clone(),
            events,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let orphan_msg = match &result {
            Err(_) => "Job crashed unexpectedly",
            _ => "Job stopped unexpectedly",
        };
        let _ = reconcile_ctx.reconcile_orphan_job(&job_id, orphan_msg);

        cancel_flags.lock().unwrap().remove(&job_id);
    });
}

async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let Some(expected) = state.auth_token.as_deref() else {
        return next.run(req).await;
    };

    // Allow Bearer header or ?token= query param (needed for browser EventSource SSE).
    let header_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(|t| t == expected)
        .unwrap_or(false);

    let query_ok = req
        .uri()
        .query()
        .map(|q| {
            q.split('&').any(|pair| {
                pair.strip_prefix("token=")
                    .map(|t| t == expected)
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);

    if header_ok || query_ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Unauthorized — invalid or missing Bearer token" })),
        )
            .into_response()
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/health", get(api_health))
        .route("/dashboard", get(api_dashboard_stats))
        .route("/models", get(api_list_models))
        .route("/model", get(api_get_model))
        .route("/models/rescan", post(api_rescan_models))
        .route("/settings", get(api_get_settings).put(api_save_settings))
        .route("/apps", get(api_check_running_apps))
        .route("/drives", get(api_list_drives).post(api_add_drive))
        .route("/drives/:id", delete(api_remove_drive))
        .route("/drives/import", post(api_import_from_drive))
        .route("/jobs", get(api_list_jobs))
        .route("/jobs/:id", get(api_get_job))
        .route("/jobs/:id/cancel", post(api_cancel_job))
        .route("/operations/backup", post(api_start_backup))
        .route("/operations/sync", post(api_start_sync))
        .route("/operations/restore", post(api_start_restore))
        .route("/operations/delete", post(api_start_delete))
        .route("/operations/offload", post(api_start_offload))
        .route("/operations/reverse-offload", post(api_reverse_offload))
        .route("/operations/backup-all", post(api_start_backup_all))
        .route("/operations/sync-all", post(api_start_sync_all))
        .route("/operations/restore-all", post(api_start_restore_all))
        .route("/machines", get(api_list_machines).post(api_add_machine))
        .route("/machines/:id", delete(api_remove_machine))
        .route("/machines/:id/scan", post(api_scan_machine))
        .route("/machines/:id/test", post(api_test_machine))
        .route("/fs/list", get(api_fs_list))
        .route("/events", get(api_events))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .nest("/api", api)
        .fallback(serve_frontend)
        .layer(cors)
        .with_state(state)
}

async fn serve_frontend(uri: axum::http::Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(file) = FrontendAssets::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return ([(header::CONTENT_TYPE, mime.as_ref())], file.data).into_response();
    }

    // SPA fallback: serve index.html for client-side routes like /models, /machines, etc.
    if let Some(index) = FrontendAssets::get("index.html") {
        return ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], index.data).into_response();
    }

    (
        StatusCode::NOT_FOUND,
        "Frontend assets not built. Run `npm run build` before compiling.",
    )
        .into_response()
}

fn current_hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "lmdepot-host".to_string())
}

async fn api_health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        hostname: current_hostname(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    })
}

async fn api_dashboard_stats(State(state): State<Arc<AppState>>) -> AppResult<Json<DashboardStats>> {
    let mut stats = state.db.dashboard_stats()?;
    let drives = enrich_drives(state.db.list_backup_drives()?);
    stats.mounted_drives = count_mounted(&drives);
    Ok(Json(stats))
}

#[derive(Deserialize)]
struct ListModelsQuery {
    source: Option<String>,
    machine_id: Option<String>,
}

async fn api_list_models(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ListModelsQuery>,
) -> AppResult<Json<Vec<ModelWithBackups>>> {
    let models = state
        .db
        .list_models_filtered(q.source.as_deref(), q.machine_id.as_deref())?;
    let drives = enrich_drives(state.db.list_backup_drives()?);
    let drive_map: HashMap<String, _> = drives.iter().map(|d| (d.id.clone(), d)).collect();

    let enriched = models
        .into_iter()
        .map(|mut m| {
            for b in &mut m.backups {
                if let Some(d) = drive_map.get(&b.drive_id) {
                    if !d.is_mounted {
                        b.status = "missing".to_string();
                    }
                }
            }
            m
        })
        .collect();
    Ok(Json(enriched))
}

#[derive(Deserialize)]
struct GetModelQuery {
    id: String,
}

async fn api_get_model(
    State(state): State<Arc<AppState>>,
    Query(q): Query<GetModelQuery>,
) -> AppResult<Json<Option<ModelWithBackups>>> {
    let Some(mut model) = state.db.get_model(&q.id)? else {
        return Ok(Json(None));
    };
    let drives = enrich_drives(state.db.list_backup_drives()?);
    let drive_map: HashMap<String, _> = drives.iter().map(|d| (d.id.clone(), d)).collect();
    for b in &mut model.backups {
        if let Some(d) = drive_map.get(&b.drive_id) {
            if !d.is_mounted {
                b.status = "missing".to_string();
            }
        }
    }
    Ok(Json(Some(model)))
}

#[derive(Deserialize)]
struct RescanQuery {
    local_only: Option<bool>,
}

async fn api_rescan_models(
    State(state): State<Arc<AppState>>,
    Query(q): Query<RescanQuery>,
) -> AppResult<Json<Vec<ModelRecord>>> {
    let db = state.db.clone();
    let mut all = tokio::task::spawn_blocking(move || scan_and_persist(&db))
        .await
        .map_err(|e| AppError::msg(e.to_string()))??;

    if !q.local_only.unwrap_or(false) {
        let machines = state.db.list_machines()?;
        for machine in machines {
            match scan_machine_and_persist(&state.db, &machine).await {
                Ok(mut remote_models) => all.append(&mut remote_models),
                Err(e) => {
                    tracing::warn!("Remote scan failed for {}: {}", machine.name, e);
                }
            }
        }
    }

    Ok(Json(all))
}

async fn api_get_settings(State(state): State<Arc<AppState>>) -> AppResult<Json<AppSettings>> {
    Ok(Json(state.db.get_settings()?))
}

async fn api_save_settings(
    State(state): State<Arc<AppState>>,
    Json(settings): Json<AppSettings>,
) -> AppResult<StatusCode> {
    state.db.save_settings(&settings)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_check_running_apps() -> Json<RunningAppsCheck> {
    Json(check_running_apps())
}

async fn api_list_drives(State(state): State<Arc<AppState>>) -> AppResult<Json<Vec<BackupDrive>>> {
    Ok(Json(enrich_drives(state.db.list_backup_drives()?)))
}

#[derive(Deserialize)]
struct AddDriveReq {
    label: String,
    root_path: String,
    is_default: bool,
}

async fn api_add_drive(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddDriveReq>,
) -> AppResult<Json<BackupDrive>> {
    let path = expand_tilde(&req.root_path);
    if !path.exists() {
        return Err(AppError::msg("Path does not exist"));
    }
    let drive = BackupDrive {
        id: Uuid::new_v4().to_string(),
        label: req.label,
        root_path: path.to_string_lossy().to_string(),
        volume_id: volume_id_for_path(&path),
        is_default: req.is_default,
        last_seen_at: Some(chrono::Utc::now().to_rfc3339()),
        is_mounted: true,
    };
    state.db.add_backup_drive(&drive)?;
    Ok(Json(drive))
}

async fn api_remove_drive(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> AppResult<StatusCode> {
    state.db.remove_backup_drive(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ImportDriveReq {
    drive_id: Option<String>,
}

async fn api_import_from_drive(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ImportDriveReq>,
) -> AppResult<Json<ImportFromDriveResult>> {
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || match req.drive_id {
        Some(id) => import_from_drive(&db, &id),
        None => import_from_all_mounted_drives(&db),
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))??;
    Ok(Json(res))
}

#[derive(Deserialize)]
struct ListJobsQuery {
    limit: Option<u32>,
}

async fn api_list_jobs(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ListJobsQuery>,
) -> AppResult<Json<Vec<JobRecord>>> {
    Ok(Json(state.db.list_jobs(q.limit.unwrap_or(50))?))
}

async fn api_get_job(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> AppResult<Json<Option<JobRecord>>> {
    Ok(Json(state.db.get_job(&id)?))
}

async fn api_cancel_job(
    State(state): State<Arc<AppState>>,
    AxumPath(job_id): AxumPath<String>,
) -> AppResult<StatusCode> {
    if let Some(flag) = state.cancel_flags.lock().unwrap().get(&job_id) {
        flag.store(true, Ordering::Relaxed);
        return Ok(StatusCode::NO_CONTENT);
    }

    if state
        .db
        .force_finish_job(&job_id, "cancelled", "Cancelled by user")?
    {
        if let Some(job) = state.db.get_job(&job_id)? {
            let ctx = JobContext {
                db: state.db.clone(),
                events: state.events.clone(),
                cancelled: Arc::new(AtomicBool::new(false)),
            };
            ctx.emit_progress(&job, "cancelled");
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ModelDriveReq {
    model_id: String,
    drive_id: String,
}

#[derive(Deserialize)]
struct RestoreReq {
    model_id: String,
    drive_id: String,
    target_path: Option<String>,
}

#[derive(Deserialize)]
struct DeleteReq {
    model_id: String,
    drive_id: Option<String>,
    scope: DeleteScope,
}

#[derive(Deserialize)]
struct DriveOnlyReq {
    drive_id: String,
}

async fn api_start_backup(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ModelDriveReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        backup::run(&ctx, &jid, &req.model_id, &req.drive_id)
    });
    Ok(Json(job_id))
}

async fn api_start_sync(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ModelDriveReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        sync::run(&ctx, &jid, &req.model_id, &req.drive_id)
    });
    Ok(Json(job_id))
}

async fn api_start_restore(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RestoreReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        restore::run(&ctx, &jid, &req.model_id, &req.drive_id, req.target_path)
    });
    Ok(Json(job_id))
}

async fn api_start_delete(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DeleteReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        op_delete::run(&ctx, &jid, &req.model_id, req.drive_id, req.scope)
    });
    Ok(Json(job_id))
}

async fn api_start_offload(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ModelDriveReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        offload::run(&ctx, &jid, &req.model_id, &req.drive_id)
    });
    Ok(Json(job_id))
}

async fn api_reverse_offload(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ModelDriveReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        offload::reverse_offload(&ctx, &jid, &req.model_id, &req.drive_id)
    });
    Ok(Json(job_id))
}

async fn api_start_backup_all(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DriveOnlyReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        batch::backup_all(&ctx, &jid, &req.drive_id)
    });
    Ok(Json(job_id))
}

async fn api_start_sync_all(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DriveOnlyReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        batch::sync_all(&ctx, &jid, &req.drive_id)
    });
    Ok(Json(job_id))
}

async fn api_start_restore_all(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DriveOnlyReq>,
) -> AppResult<Json<String>> {
    let job_id = Uuid::new_v4().to_string();
    let jid = job_id.clone();
    spawn_job(&state, job_id.clone(), move |ctx| {
        batch::restore_all(&ctx, &jid, &req.drive_id)
    });
    Ok(Json(job_id))
}

// --- Multi-machine endpoints ---

async fn api_list_machines(
    State(state): State<Arc<AppState>>,
) -> AppResult<Json<Vec<MachineRecord>>> {
    let mut machines = state.db.list_machines()?;
    // Do not leak raw auth tokens back to the browser unnecessarily (mask if present).
    for m in &mut machines {
        if m.auth_token.as_ref().map(|t| !t.is_empty()).unwrap_or(false) {
            m.auth_token = Some("••••••••".to_string());
        }
    }
    Ok(Json(machines))
}

#[derive(Deserialize)]
struct AddMachineReq {
    name: String,
    endpoint_url: String,
    auth_token: Option<String>,
}

async fn api_add_machine(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddMachineReq>,
) -> AppResult<Json<MachineRecord>> {
    let name = req.name.trim().to_string();
    let endpoint = req.endpoint_url.trim().to_string();
    if name.is_empty() || endpoint.is_empty() {
        return Err(AppError::msg("Name and endpoint URL are required"));
    }
    let token = req.auth_token.filter(|t| !t.trim().is_empty());

    let health = check_health(&endpoint, token.as_deref()).await.ok();
    let machine = MachineRecord {
        id: Uuid::new_v4().to_string(),
        name,
        endpoint_url: endpoint,
        auth_token: token,
        os: health.as_ref().map(|h| h.os.clone()),
        arch: health.as_ref().map(|h| h.arch.clone()),
        last_seen_at: health.as_ref().map(|_| chrono::Utc::now().to_rfc3339()),
        is_online: health.is_some(),
    };
    state.db.add_machine(&machine)?;

    let mut resp = machine;
    if resp.auth_token.is_some() {
        resp.auth_token = Some("••••••••".to_string());
    }
    Ok(Json(resp))
}

async fn api_remove_machine(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> AppResult<StatusCode> {
    state.db.remove_machine(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_test_machine(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> AppResult<Json<HealthResponse>> {
    let machine = state
        .db
        .get_machine(&id)?
        .ok_or_else(|| AppError::msg("Machine not found"))?;
    match check_health(&machine.endpoint_url, machine.auth_token.as_deref()).await {
        Ok(h) => {
            let _ = state
                .db
                .update_machine_status(&id, Some(&h.os), Some(&h.arch), true);
            Ok(Json(h))
        }
        Err(e) => {
            let _ = state.db.update_machine_status(&id, None, None, false);
            Err(e)
        }
    }
}

async fn api_scan_machine(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> AppResult<Json<Vec<ModelRecord>>> {
    let machine = state
        .db
        .get_machine(&id)?
        .ok_or_else(|| AppError::msg("Machine not found"))?;
    let models = scan_machine_and_persist(&state.db, &machine).await?;
    Ok(Json(models))
}

// --- Server-side directory browser (replaces native OS file dialog in browser UI) ---

#[derive(Deserialize)]
struct FsListQuery {
    path: Option<String>,
}

async fn api_fs_list(Query(q): Query<FsListQuery>) -> AppResult<Json<FsListResponse>> {
    let target = match q.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => expand_tilde(p),
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")),
    };

    if !target.is_dir() {
        return Err(AppError::msg(format!(
            "Not a directory: {}",
            target.display()
        )));
    }

    let mut entries = Vec::new();
    for entry in std::fs::read_dir(&target)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        entries.push(FsEntry {
            name,
            path: path.to_string_lossy().to_string(),
            is_dir: true,
        });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    let parent_path = target
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .filter(|s| !s.is_empty());

    Ok(Json(FsListResponse {
        current_path: target.to_string_lossy().to_string(),
        parent_path,
        entries,
    }))
}

// --- Server-Sent Events (SSE) for real-time job progress ---

async fn api_events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(event) => match serde_json::to_string(&event) {
            Ok(json) => Some(Ok(Event::default().event("job-progress").data(json))),
            Err(_) => None,
        },
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}
