use super::{
    cleanup_unreferenced_hf_blobs, collect_hf_snapshot_blobs, new_job, prepare_backup_path,
    run_copy_with_job, run_copy_with_job_hashed, write_manifest_with_hashes, JobContext,
};
use crate::core::copy_engine::{self, create_symlink};
use crate::core::drive_monitor::ensure_drive_mounted;
use crate::core::process_check::validate_source_app_not_running;
use crate::error::{AppError, AppResult};
use std::path::Path;
use uuid::Uuid;

pub fn run(ctx: &JobContext, job_id: &str, model_id: &str, drive_id: &str) -> AppResult<()> {
    let mut job = new_job(job_id, "offload", model_id, drive_id);
    ctx.db.create_job(&job)?;

    let result = (|| -> AppResult<()> {
        let settings = ctx.db.get_settings()?;

        let model = ctx
            .db
            .get_model(model_id)?
            .ok_or_else(|| AppError::msg("Model not found"))?
            .model;

        if model.source == "ollama" {
            return Err(AppError::msg(
                "Ollama models share a content-addressed blob store and cannot be offloaded individually. Use Backup + Delete from source, or move OLLAMA_MODELS.",
            ));
        }

        validate_source_app_not_running(settings.warn_if_app_running, &model.source)?;

        let source_path = Path::new(&model.primary_path);
        if copy_engine::is_symlink(source_path) {
            return Err(AppError::msg("Model is already offloaded"));
        }

        let (_drive, backup_path) = prepare_backup_path(&ctx.db, drive_id, &model)?;

        ctx.check_cancelled()?;
        std::fs::create_dir_all(&backup_path)?;

        let source = Path::new(&model.primary_path);
        let (_bytes, hashes) = run_copy_with_job_hashed(
            ctx,
            &mut job,
            source,
            &backup_path,
            &model.files,
            settings.verify_hashes,
        )?;
        ctx.check_cancelled()?;
        write_manifest_with_hashes(&backup_path, &model, settings.verify_hashes, &hashes)?;

        let hf_blobs = if model.source == "huggingface" {
            collect_hf_snapshot_blobs(source)
        } else {
            Vec::new()
        };

        copy_engine::remove_dir_all(source)?;
        create_symlink(&backup_path, source)?;

        if !hf_blobs.is_empty() {
            cleanup_unreferenced_hf_blobs(source, &hf_blobs);
        }

        ctx.db.upsert_model_backup(
            &Uuid::new_v4().to_string(),
            model_id,
            drive_id,
            &backup_path.to_string_lossy(),
            "offloaded",
        )?;
        Ok(())
    })();

    match result {
        Ok(()) => ctx.finish_job(&mut job, true, "Offload completed")?,
        Err(e) => {
            let msg = e.to_string();
            ctx.finish_job(&mut job, false, &msg)?;
            return Err(e);
        }
    }
    Ok(())
}

pub fn reverse_offload(ctx: &JobContext, job_id: &str, model_id: &str, drive_id: &str) -> AppResult<()> {
    let mut job = new_job(job_id, "reverse_offload", model_id, drive_id);
    job.message = Some("Reversing offload...".to_string());
    ctx.db.create_job(&job)?;

    let result = (|| -> AppResult<()> {
        let settings = ctx.db.get_settings()?;

        let model_with = ctx
            .db
            .get_model(model_id)?
            .ok_or_else(|| AppError::msg("Model not found"))?;

        let model = model_with.model;
        validate_source_app_not_running(settings.warn_if_app_running, &model.source)?;

        let drive = ctx
            .db
            .get_backup_drive(drive_id)?
            .ok_or_else(|| AppError::msg("Backup drive not found"))?;
        ensure_drive_mounted(&drive)?;

        let source_path = Path::new(&model.primary_path);
        if !copy_engine::is_symlink(source_path) {
            return Err(AppError::msg("Model is not offloaded"));
        }

        let backup_entry = model_with
            .backups
            .iter()
            .find(|b| b.drive_id == drive_id)
            .ok_or_else(|| AppError::msg("No backup found on this drive"))?;
        let backup_path = backup_entry
            .backup_path
            .as_ref()
            .ok_or_else(|| AppError::msg("Backup path missing"))?;

        let target = source_path
            .read_link()
            .map_err(|e| AppError::msg(e.to_string()))?;
        if !paths_match(&target, Path::new(backup_path)) {
            return Err(AppError::msg(
                "Symlink does not point to the backup on the selected drive",
            ));
        }
        if !target.is_dir() {
            return Err(AppError::msg(format!(
                "Backup directory not accessible at {}",
                target.display()
            )));
        }

        ctx.check_cancelled()?;
        copy_engine::remove_file_or_dir(source_path)?;
        std::fs::create_dir_all(source_path)?;

        if let Err(e) = run_copy_with_job(ctx, &mut job, &target, source_path, &model.files) {
            // Restore the symlink so the model remains usable if copy is cancelled or fails.
            let _ = copy_engine::remove_dir_all(source_path);
            let _ = create_symlink(&target, source_path);
            return Err(e);
        }
        ctx.check_cancelled()?;
        copy_engine::remove_dir_all(&target)?;
        ctx.db.delete_model_backup(model_id, drive_id)?;
        Ok(())
    })();

    match result {
        Ok(()) => ctx.finish_job(&mut job, true, "Offload reversed")?,
        Err(e) => {
            let msg = e.to_string();
            ctx.finish_job(&mut job, false, &msg)?;
            return Err(e);
        }
    }
    Ok(())
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize()) {
        return a == b;
    }
    false
}
