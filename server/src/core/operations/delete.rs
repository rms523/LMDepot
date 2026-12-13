use super::{
    cleanup_unreferenced_hf_blobs, collect_hf_snapshot_blobs, delete_ollama_model_files, new_job,
    JobContext,
};
use crate::core::copy_engine;
use crate::core::drive_monitor::ensure_drive_mounted;
use crate::core::process_check::validate_source_app_not_running;
use crate::error::{AppError, AppResult};
use crate::types::{DeleteScope, ModelRecord};
use std::path::Path;

fn delete_model_source(model: &ModelRecord) -> AppResult<()> {
    let path = Path::new(&model.primary_path);
    if model.source == "ollama" {
        return delete_ollama_model_files(model);
    }
    if copy_engine::is_symlink(path) {
        return copy_engine::remove_file_or_dir(path);
    }
    if model.source == "huggingface" {
        let candidate_blobs = collect_hf_snapshot_blobs(path);
        copy_engine::remove_dir_all(path)?;
        cleanup_unreferenced_hf_blobs(path, &candidate_blobs);
        return Ok(());
    }
    copy_engine::remove_dir_all(path)
}

pub fn run(
    ctx: &JobContext,
    job_id: &str,
    model_id: &str,
    drive_id: Option<String>,
    scope: DeleteScope,
) -> AppResult<()> {
    let mut job = new_job(job_id, "delete", model_id, drive_id.as_deref().unwrap_or(""));
    if drive_id.is_none() {
        job.drive_id = None;
    }
    ctx.db.create_job(&job)?;

    let result = (|| -> AppResult<&'static str> {
        let settings = ctx.db.get_settings()?;

        let model_with = ctx
            .db
            .get_model(model_id)?
            .ok_or_else(|| AppError::msg("Model not found"))?;

        if !matches!(scope, DeleteScope::BackupOnly) {
            validate_source_app_not_running(
                settings.warn_if_app_running,
                &model_with.model.source,
            )?;
        }

        ctx.check_cancelled()?;

        match scope {
            DeleteScope::SourceOnly => {
                delete_model_source(&model_with.model)?;
            }
            DeleteScope::BackupOnly => {
                let drive_id = drive_id.ok_or_else(|| AppError::msg("Drive required"))?;
                let backup = model_with
                    .backups
                    .iter()
                    .find(|b| b.drive_id == drive_id)
                    .ok_or_else(|| AppError::msg("Backup not found"))?;
                let backup_path = backup
                    .backup_path
                    .as_ref()
                    .ok_or_else(|| AppError::msg("Backup path missing"))?;
                let drive = ctx
                    .db
                    .get_backup_drive(&drive_id)?
                    .ok_or_else(|| AppError::msg("Drive not found"))?;
                ensure_drive_mounted(&drive)?;
                copy_engine::remove_dir_all(Path::new(backup_path))?;
                ctx.db.delete_model_backup(model_id, &drive_id)?;
            }
            DeleteScope::Both => {
                let drive_id = drive_id.ok_or_else(|| AppError::msg("Drive required"))?;
                let backup = model_with
                    .backups
                    .iter()
                    .find(|b| b.drive_id == drive_id)
                    .ok_or_else(|| AppError::msg("Backup not found"))?;
                let drive = ctx
                    .db
                    .get_backup_drive(&drive_id)?
                    .ok_or_else(|| AppError::msg("Drive not found"))?;
                ensure_drive_mounted(&drive)?;

                delete_model_source(&model_with.model)?;
                if let Some(backup_path) = &backup.backup_path {
                    copy_engine::remove_dir_all(Path::new(backup_path))?;
                }
                ctx.db.delete_model_backup(model_id, &drive_id)?;
                ctx.db.delete_model(model_id)?;
                return Ok("Delete completed");
            }
        }

        if matches!(scope, DeleteScope::SourceOnly) {
            if model_with.backups.is_empty() {
                ctx.db.delete_model(model_id)?;
                return Ok("Source deleted");
            }
            return Ok("Source deleted; backup retained — use Restore to recover");
        }

        Ok("Delete completed")
    })();

    match result {
        Ok(msg) => ctx.finish_job(&mut job, true, msg)?,
        Err(e) => {
            let msg = e.to_string();
            ctx.finish_job(&mut job, false, &msg)?;
            return Err(e);
        }
    }
    Ok(())
}
