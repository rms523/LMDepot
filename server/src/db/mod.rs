mod schema_embed {
    pub const SCHEMA: &str = include_str!("schema.sql");
}

use crate::core::copy_engine;
use crate::error::{AppError, AppResult};
use crate::types::{
    AppSettings, BackupDrive, DashboardStats, JobRecord, MachineRecord, ModelBackupStatus,
    ModelFileRecord, ModelRecord, ModelWithBackups,
};
use chrono::Utc;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(app_data_dir: &Path) -> AppResult<Self> {
        std::fs::create_dir_all(app_data_dir)?;
        let db_path = app_data_dir.join("lmdepot.db");
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(schema_embed::SCHEMA)?;
        // Backwards-compatible migration for existing databases created before multi-machine support.
        let _ = conn.execute(
            "ALTER TABLE models ADD COLUMN machine_id TEXT NOT NULL DEFAULT 'local'",
            [],
        );
        conn.execute(
            "UPDATE models SET source = 'huggingface' WHERE source = 'unsloth'",
            [],
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn get_settings(&self) -> AppResult<AppSettings> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut settings = AppSettings::default();
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let non_empty = |v: String| if v.trim().is_empty() { None } else { Some(v) };
        for row in rows {
            let (key, value) = row?;
            match key.as_str() {
                "lmstudio_path_override" => settings.lmstudio_path_override = non_empty(value),
                "hf_cache_path_override" => settings.hf_cache_path_override = non_empty(value),
                "omlx_path_override" => settings.omlx_path_override = non_empty(value),
                "ollama_models_override" => settings.ollama_models_override = non_empty(value),
                "jan_data_override" => settings.jan_data_override = non_empty(value),
                "mlx_serve_path_override" => settings.mlx_serve_path_override = non_empty(value),
                "custom_model_dirs" => {
                    if !value.trim().is_empty() {
                        if let Ok(dirs) = serde_json::from_str::<Vec<String>>(&value) {
                            settings.custom_model_dirs = dirs
                                .into_iter()
                                .map(|d| d.trim().to_string())
                                .filter(|d| !d.is_empty())
                                .collect();
                        }
                    }
                }
                "verify_hashes" => settings.verify_hashes = value == "true",
                "warn_if_app_running" => settings.warn_if_app_running = value == "true",
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let custom_dirs_clean: Vec<String> = settings
            .custom_model_dirs
            .iter()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .collect();
        let custom_dirs_json = serde_json::to_string(&custom_dirs_clean)?;
        let pairs = [
            (
                "lmstudio_path_override",
                settings
                    .lmstudio_path_override
                    .clone()
                    .unwrap_or_default(),
            ),
            (
                "hf_cache_path_override",
                settings
                    .hf_cache_path_override
                    .clone()
                    .unwrap_or_default(),
            ),
            (
                "omlx_path_override",
                settings.omlx_path_override.clone().unwrap_or_default(),
            ),
            (
                "ollama_models_override",
                settings
                    .ollama_models_override
                    .clone()
                    .unwrap_or_default(),
            ),
            (
                "jan_data_override",
                settings.jan_data_override.clone().unwrap_or_default(),
            ),
            (
                "mlx_serve_path_override",
                settings
                    .mlx_serve_path_override
                    .clone()
                    .unwrap_or_default(),
            ),
            ("custom_model_dirs", custom_dirs_json),
            (
                "verify_hashes",
                settings.verify_hashes.to_string(),
            ),
            (
                "warn_if_app_running",
                settings.warn_if_app_running.to_string(),
            ),
        ];
        let tx = conn.unchecked_transaction()?;
        for (key, value) in pairs {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_models(&self, models: &[ModelRecord]) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let tx = conn.unchecked_transaction()?;
        for model in models {
            let machine_id = if model.machine_id.is_empty() {
                "local"
            } else {
                model.machine_id.as_str()
            };
            tx.execute(
                "INSERT INTO models (id, display_name, source, primary_path, total_bytes, file_count, scanned_at, revision, machine_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                   display_name = excluded.display_name,
                   primary_path = excluded.primary_path,
                   total_bytes = excluded.total_bytes,
                   file_count = excluded.file_count,
                   scanned_at = excluded.scanned_at,
                   revision = excluded.revision,
                   machine_id = excluded.machine_id",
                params![
                    model.id,
                    model.display_name,
                    model.source,
                    model.primary_path,
                    model.total_bytes,
                    model.file_count,
                    model.scanned_at,
                    model.revision,
                    machine_id,
                ],
            )?;
            tx.execute("DELETE FROM model_files WHERE model_id = ?1", params![model.id])?;
            for file in &model.files {
                tx.execute(
                    "INSERT INTO model_files (model_id, relative_path, size, modified_at) VALUES (?1, ?2, ?3, ?4)",
                    params![model.id, file.relative_path, file.size, file.modified_at],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_models(&self, source_filter: Option<&str>) -> AppResult<Vec<ModelWithBackups>> {
        self.list_models_filtered(source_filter, None)
    }

    pub fn list_models_filtered(
        &self,
        source_filter: Option<&str>,
        machine_filter: Option<&str>,
    ) -> AppResult<Vec<ModelWithBackups>> {
        let (rows, mut files_by_model, mut backups_by_model, machine_names) = {
            let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
            let rows: Vec<ModelRecord> = match (source_filter, machine_filter) {
                (Some(src), Some(mid)) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, display_name, source, primary_path, total_bytes, file_count, scanned_at, revision, machine_id
                         FROM models WHERE source = ?1 AND machine_id = ?2 ORDER BY display_name",
                    )?;
                    let res = stmt
                        .query_map(params![src, mid], map_model_row)?
                        .collect::<Result<Vec<_>, _>>()?;
                    res
                }
                (Some(src), None) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, display_name, source, primary_path, total_bytes, file_count, scanned_at, revision, machine_id
                         FROM models WHERE source = ?1 ORDER BY display_name",
                    )?;
                    let res = stmt
                        .query_map(params![src], map_model_row)?
                        .collect::<Result<Vec<_>, _>>()?;
                    res
                }
                (None, Some(mid)) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, display_name, source, primary_path, total_bytes, file_count, scanned_at, revision, machine_id
                         FROM models WHERE machine_id = ?1 ORDER BY display_name",
                    )?;
                    let res = stmt
                        .query_map(params![mid], map_model_row)?
                        .collect::<Result<Vec<_>, _>>()?;
                    res
                }
                (None, None) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, display_name, source, primary_path, total_bytes, file_count, scanned_at, revision, machine_id
                         FROM models ORDER BY display_name",
                    )?;
                    let res = stmt
                        .query_map([], map_model_row)?
                        .collect::<Result<Vec<_>, _>>()?;
                    res
                }
            };

            let mut machine_names: HashMap<String, String> = HashMap::new();
            let mut mstmt = conn.prepare("SELECT id, name FROM machines")?;
            let mrows = mstmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for mrow in mrows {
                let (id, name) = mrow?;
                machine_names.insert(id, name);
            }

            let mut files_by_model: HashMap<String, Vec<ModelFileRecord>> = HashMap::new();
            let mut fstmt = conn.prepare(
                "SELECT model_id, relative_path, size, modified_at FROM model_files ORDER BY model_id, relative_path",
            )?;
            let frows = fstmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    ModelFileRecord {
                        relative_path: row.get(1)?,
                        size: row.get(2)?,
                        modified_at: row.get(3)?,
                    },
                ))
            })?;
            for frow in frows {
                let (mid, rec) = frow?;
                files_by_model.entry(mid).or_default().push(rec);
            }

            let mut backups_by_model: HashMap<String, Vec<ModelBackupStatus>> = HashMap::new();
            let mut bstmt = conn.prepare(
                "SELECT mb.model_id, mb.drive_id, bd.label, mb.status, mb.backup_path, mb.last_synced_at
                 FROM model_backups mb
                 JOIN backup_drives bd ON bd.id = mb.drive_id",
            )?;
            let brows = bstmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    ModelBackupStatus {
                        drive_id: row.get(1)?,
                        drive_label: row.get(2)?,
                        status: row.get(3)?,
                        backup_path: row.get(4)?,
                        last_synced_at: row.get(5)?,
                    },
                ))
            })?;
            for brow in brows {
                let (mid, rec) = brow?;
                backups_by_model.entry(mid).or_default().push(rec);
            }

            (rows, files_by_model, backups_by_model, machine_names)
        };

        // Perform filesystem stat checks outside the DB mutex lock.
        let mut result = Vec::with_capacity(rows.len());
        for mut model in rows {
            model.files = files_by_model.remove(&model.id).unwrap_or_default();
            let backups = backups_by_model.remove(&model.id).unwrap_or_default();
            let is_local = model.machine_id == "local";
            let machine_name = if is_local {
                "Local".to_string()
            } else {
                machine_names
                    .get(&model.machine_id)
                    .cloned()
                    .unwrap_or_else(|| model.machine_id.clone())
            };
            let source_present = if is_local {
                Self::model_source_present(&model)
            } else {
                true
            };
            let is_offloaded = if is_local {
                Self::is_offloaded_path(&model.primary_path)
            } else {
                false
            };
            result.push(ModelWithBackups {
                machine_name,
                source_present,
                is_offloaded,
                model,
                backups,
            });
        }
        Ok(result)
    }

    pub fn get_model(&self, model_id: &str) -> AppResult<Option<ModelWithBackups>> {
        let fetched = {
            let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
            let mut stmt = conn.prepare(
                "SELECT id, display_name, source, primary_path, total_bytes, file_count, scanned_at, revision, machine_id FROM models WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map(params![model_id], map_model_row)?;
            if let Some(row) = rows.next() {
                let mut model = row?;
                model.files = self.get_model_files_inner(&conn, &model.id)?;
                let backups = self.get_backup_status_inner(&conn, &model.id)?;
                let machine_name = if model.machine_id == "local" {
                    "Local".to_string()
                } else {
                    conn.query_row(
                        "SELECT name FROM machines WHERE id = ?1",
                        params![model.machine_id],
                        |r| r.get::<_, String>(0),
                    )
                    .unwrap_or_else(|_| model.machine_id.clone())
                };
                Some((model, backups, machine_name))
            } else {
                None
            }
        };

        Ok(fetched.map(|(model, backups, machine_name)| {
            let is_local = model.machine_id == "local";
            let source_present = if is_local {
                Self::model_source_present(&model)
            } else {
                true
            };
            let is_offloaded = if is_local {
                Self::is_offloaded_path(&model.primary_path)
            } else {
                false
            };
            ModelWithBackups {
                machine_name,
                source_present,
                is_offloaded,
                model,
                backups,
            }
        }))
    }

    fn model_source_present(model: &ModelRecord) -> bool {
        let root = Path::new(&model.primary_path);
        if model.source == "ollama" {
            // Ollama models share ~/.ollama/models; check that at least one model file (e.g. manifest) exists.
            if let Some(manifest) = model
                .files
                .iter()
                .find(|f| f.relative_path.starts_with("manifests/"))
                .or_else(|| model.files.first())
            {
                return root.join(&manifest.relative_path).exists();
            }
        }
        root.exists()
    }

    fn is_offloaded_path(path: &str) -> bool {
        copy_engine::is_symlink(Path::new(path))
    }

    fn get_model_files_inner(
        &self,
        conn: &Connection,
        model_id: &str,
    ) -> AppResult<Vec<ModelFileRecord>> {
        let mut stmt = conn.prepare(
            "SELECT relative_path, size, modified_at FROM model_files WHERE model_id = ?1 ORDER BY relative_path",
        )?;
        let files = stmt
            .query_map(params![model_id], |row| {
                Ok(ModelFileRecord {
                    relative_path: row.get(0)?,
                    size: row.get(1)?,
                    modified_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(files)
    }

    fn get_backup_status_inner(
        &self,
        conn: &Connection,
        model_id: &str,
    ) -> AppResult<Vec<ModelBackupStatus>> {
        let mut stmt = conn.prepare(
            "SELECT mb.drive_id, bd.label, mb.status, mb.backup_path, mb.last_synced_at
             FROM model_backups mb
             JOIN backup_drives bd ON bd.id = mb.drive_id
             WHERE mb.model_id = ?1",
        )?;
        let backups = stmt
            .query_map(params![model_id], |row| {
                Ok(ModelBackupStatus {
                    drive_id: row.get(0)?,
                    drive_label: row.get(1)?,
                    status: row.get(2)?,
                    backup_path: row.get(3)?,
                    last_synced_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(backups)
    }

    pub fn remove_stale_models(&self, current_ids: &[String]) -> AppResult<()> {
        self.remove_stale_models_for_machine("local", current_ids)
    }

    pub fn remove_stale_models_for_machine(
        &self,
        machine_id: &str,
        current_ids: &[String],
    ) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        if current_ids.is_empty() {
            conn.execute(
                "DELETE FROM models WHERE machine_id = ?1
                 AND id NOT IN (SELECT DISTINCT model_id FROM model_backups)",
                params![machine_id],
            )?;
            return Ok(());
        }
        let placeholders = current_ids
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "DELETE FROM models WHERE machine_id = ?1
             AND id NOT IN ({placeholders})
             AND id NOT IN (SELECT DISTINCT model_id FROM model_backups)"
        );
        let mut params_vec: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(current_ids.len() + 1);
        params_vec.push(&machine_id);
        for id in current_ids {
            params_vec.push(id as &dyn rusqlite::ToSql);
        }
        conn.execute(&sql, params_vec.as_slice())?;
        Ok(())
    }

    pub fn add_machine(&self, machine: &MachineRecord) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute(
            "INSERT INTO machines (id, name, endpoint_url, auth_token, os, arch, last_seen_at, is_online)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                machine.id,
                machine.name,
                machine.endpoint_url,
                machine.auth_token,
                machine.os,
                machine.arch,
                machine.last_seen_at,
                machine.is_online as i32,
            ],
        )?;
        Ok(())
    }

    pub fn list_machines(&self) -> AppResult<Vec<MachineRecord>> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, endpoint_url, auth_token, os, arch, last_seen_at, is_online
             FROM machines ORDER BY name",
        )?;
        let rows = stmt
            .query_map([], map_machine_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_machine(&self, machine_id: &str) -> AppResult<Option<MachineRecord>> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, endpoint_url, auth_token, os, arch, last_seen_at, is_online
             FROM machines WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(params![machine_id], map_machine_row)?;
        Ok(rows.next().transpose()?)
    }

    pub fn update_machine_status(
        &self,
        machine_id: &str,
        os: Option<&str>,
        arch: Option<&str>,
        is_online: bool,
    ) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let now = if is_online {
            Some(Utc::now().to_rfc3339())
        } else {
            None
        };
        conn.execute(
            "UPDATE machines SET
               os = COALESCE(?2, os),
               arch = COALESCE(?3, arch),
               last_seen_at = COALESCE(?4, last_seen_at),
               is_online = ?5
             WHERE id = ?1",
            params![machine_id, os, arch, now, is_online as i32],
        )?;
        Ok(())
    }

    pub fn remove_machine(&self, machine_id: &str) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM models WHERE machine_id = ?1", params![machine_id])?;
        tx.execute("DELETE FROM machines WHERE id = ?1", params![machine_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn add_backup_drive(&self, drive: &BackupDrive) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        if drive.is_default {
            conn.execute("UPDATE backup_drives SET is_default = 0", [])?;
        }
        conn.execute(
            "INSERT INTO backup_drives (id, label, root_path, volume_id, is_default, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                drive.id,
                drive.label,
                drive.root_path,
                drive.volume_id,
                drive.is_default as i32,
                drive.last_seen_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_backup_drives(&self) -> AppResult<Vec<BackupDrive>> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, root_path, volume_id, is_default, last_seen_at FROM backup_drives ORDER BY label",
        )?;
        let drives = stmt
            .query_map([], |row| {
                Ok(BackupDrive {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    root_path: row.get(2)?,
                    volume_id: row.get(3)?,
                    is_default: row.get::<_, i32>(4)? != 0,
                    last_seen_at: row.get(5)?,
                    is_mounted: false,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(drives)
    }

    pub fn remove_backup_drive(&self, drive_id: &str) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute("DELETE FROM backup_drives WHERE id = ?1", params![drive_id])?;
        Ok(())
    }

    pub fn get_backup_drive(&self, drive_id: &str) -> AppResult<Option<BackupDrive>> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, root_path, volume_id, is_default, last_seen_at FROM backup_drives WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(params![drive_id], |row| {
            Ok(BackupDrive {
                id: row.get(0)?,
                label: row.get(1)?,
                root_path: row.get(2)?,
                volume_id: row.get(3)?,
                is_default: row.get::<_, i32>(4)? != 0,
                last_seen_at: row.get(5)?,
                is_mounted: false,
            })
        })?;
        Ok(rows.next().transpose()?)
    }

    pub fn upsert_model_backup(
        &self,
        id: &str,
        model_id: &str,
        drive_id: &str,
        backup_path: &str,
        status: &str,
    ) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute(
            "INSERT INTO model_backups (id, model_id, drive_id, backup_path, status, last_synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(model_id, drive_id) DO UPDATE SET
               backup_path = excluded.backup_path,
               status = excluded.status,
               last_synced_at = excluded.last_synced_at",
            params![id, model_id, drive_id, backup_path, status, now],
        )?;
        Ok(())
    }

    pub fn delete_model_backup(&self, model_id: &str, drive_id: &str) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute(
            "DELETE FROM model_backups WHERE model_id = ?1 AND drive_id = ?2",
            params![model_id, drive_id],
        )?;
        Ok(())
    }

    pub fn delete_model(&self, model_id: &str) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute("DELETE FROM models WHERE id = ?1", params![model_id])?;
        Ok(())
    }

    pub fn create_job(&self, job: &JobRecord) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute(
            "INSERT INTO jobs (id, job_type, status, model_id, drive_id, progress_pct, bytes_done, bytes_total, current_file, message, created_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                job.id,
                job.job_type,
                job.status,
                job.model_id,
                job.drive_id,
                job.progress_pct,
                job.bytes_done,
                job.bytes_total,
                job.current_file,
                job.message,
                job.created_at,
                job.finished_at,
            ],
        )?;
        Ok(())
    }

    pub fn update_job(&self, job: &JobRecord) -> AppResult<()> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        conn.execute(
            "UPDATE jobs SET status = ?2, progress_pct = ?3, bytes_done = ?4, bytes_total = ?5,
             current_file = ?6, message = ?7, finished_at = ?8 WHERE id = ?1",
            params![
                job.id,
                job.status,
                job.progress_pct,
                job.bytes_done,
                job.bytes_total,
                job.current_file,
                job.message,
                job.finished_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_jobs(&self, limit: u32) -> AppResult<Vec<JobRecord>> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, job_type, status, model_id, drive_id, progress_pct, bytes_done, bytes_total, current_file, message, created_at, finished_at
             FROM jobs ORDER BY created_at DESC LIMIT ?1",
        )?;
        let jobs = stmt
            .query_map(params![limit], map_job_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(jobs)
    }

    pub fn get_job(&self, job_id: &str) -> AppResult<Option<JobRecord>> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, job_type, status, model_id, drive_id, progress_pct, bytes_done, bytes_total, current_file, message, created_at, finished_at
             FROM jobs WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(params![job_id], map_job_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Mark jobs left in `running` after a crash or force-quit as failed.
    pub fn fail_stale_running_jobs(&self, message: &str) -> AppResult<u32> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let now = Utc::now().to_rfc3339();
        let updated = conn.execute(
            "UPDATE jobs SET status = 'failed', message = ?1, finished_at = ?2 WHERE status = 'running'",
            params![message, now],
        )?;
        Ok(updated as u32)
    }

    /// Force-finish a single job if it is still marked running (orphaned / no worker).
    pub fn force_finish_job(&self, job_id: &str, status: &str, message: &str) -> AppResult<bool> {
        let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
        let now = Utc::now().to_rfc3339();
        let updated = conn.execute(
            "UPDATE jobs SET status = ?2, message = ?3, finished_at = ?4
             WHERE id = ?1 AND status = 'running'",
            params![job_id, status, message, now],
        )?;
        Ok(updated > 0)
    }

    pub fn dashboard_stats(&self) -> AppResult<DashboardStats> {
        let (
            total_models,
            total_bytes,
            lmstudio_bytes,
            huggingface_bytes,
            omlx_bytes,
            ollama_bytes,
            jan_bytes,
            mlx_serve_bytes,
            custom_bytes,
            backed_up_count,
            drive_count,
            paths,
        ) = {
            let conn = self.conn.lock().map_err(|e| AppError::msg(e.to_string()))?;
            let mut total_models: u32 = 0;
            let mut total_bytes: u64 = 0;
            let mut lmstudio_bytes: u64 = 0;
            let mut huggingface_bytes: u64 = 0;
            let mut omlx_bytes: u64 = 0;
            let mut ollama_bytes: u64 = 0;
            let mut jan_bytes: u64 = 0;
            let mut mlx_serve_bytes: u64 = 0;
            let mut custom_bytes: u64 = 0;

            let mut stmt = conn.prepare(
                "SELECT source, COUNT(*), COALESCE(SUM(total_bytes), 0) FROM models GROUP BY source",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, u64>(2)?,
                ))
            })?;
            for row in rows {
                let (src, count, bytes) = row?;
                total_models += count;
                total_bytes += bytes;
                match src.as_str() {
                    "lmstudio" => lmstudio_bytes += bytes,
                    "huggingface" | "unsloth" => huggingface_bytes += bytes,
                    "omlx" => omlx_bytes += bytes,
                    "ollama" => ollama_bytes += bytes,
                    "jan" => jan_bytes += bytes,
                    "mlx_serve" => mlx_serve_bytes += bytes,
                    "custom" => custom_bytes += bytes,
                    _ => {}
                }
            }

            let backed_up_count: u32 = conn.query_row(
                "SELECT COUNT(DISTINCT model_id) FROM model_backups WHERE status IN ('backed_up', 'offloaded')",
                [],
                |r| r.get(0),
            )?;
            let drive_count: u32 =
                conn.query_row("SELECT COUNT(*) FROM backup_drives", [], |r| r.get(0))?;
            let mut pstmt = conn.prepare("SELECT primary_path FROM models")?;
            let paths: Vec<String> = pstmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;

            (
                total_models,
                total_bytes,
                lmstudio_bytes,
                huggingface_bytes,
                omlx_bytes,
                ollama_bytes,
                jan_bytes,
                mlx_serve_bytes,
                custom_bytes,
                backed_up_count,
                drive_count,
                paths,
            )
        };

        let mut offloaded_count: u32 = 0;
        for path in &paths {
            if copy_engine::is_symlink(Path::new(path)) {
                offloaded_count += 1;
            }
        }
        let coverage = if total_models > 0 {
            (backed_up_count as f64 / total_models as f64) * 100.0
        } else {
            0.0
        };
        Ok(DashboardStats {
            total_models,
            total_bytes,
            backed_up_count,
            backup_coverage_pct: coverage,
            drive_count,
            mounted_drives: 0,
            lmstudio_bytes,
            huggingface_bytes,
            omlx_bytes,
            ollama_bytes,
            jan_bytes,
            mlx_serve_bytes,
            custom_bytes,
            offloaded_count,
        })
    }
}

fn map_model_row(row: &rusqlite::Row) -> rusqlite::Result<ModelRecord> {
    Ok(ModelRecord {
        id: row.get(0)?,
        display_name: row.get(1)?,
        source: row.get(2)?,
        primary_path: row.get(3)?,
        total_bytes: row.get(4)?,
        file_count: row.get(5)?,
        scanned_at: row.get(6)?,
        revision: row.get(7)?,
        machine_id: row.get::<_, String>(8).unwrap_or_else(|_| "local".to_string()),
        files: vec![],
    })
}

fn map_machine_row(row: &rusqlite::Row) -> rusqlite::Result<MachineRecord> {
    Ok(MachineRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        endpoint_url: row.get(2)?,
        auth_token: row.get(3)?,
        os: row.get(4)?,
        arch: row.get(5)?,
        last_seen_at: row.get(6)?,
        is_online: row.get::<_, i32>(7)? != 0,
    })
}

fn map_job_row(row: &rusqlite::Row) -> rusqlite::Result<JobRecord> {
    Ok(JobRecord {
        id: row.get(0)?,
        job_type: row.get(1)?,
        status: row.get(2)?,
        model_id: row.get(3)?,
        drive_id: row.get(4)?,
        progress_pct: row.get(5)?,
        bytes_done: row.get(6)?,
        bytes_total: row.get(7)?,
        current_file: row.get(8)?,
        message: row.get(9)?,
        created_at: row.get(10)?,
        finished_at: row.get(11)?,
    })
}
