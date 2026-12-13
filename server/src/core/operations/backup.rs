use super::{
    new_job, prepare_backup_path, run_copy_with_job_hashed, write_manifest_with_hashes, JobContext,
};
use crate::error::{AppError, AppResult};
use crate::types::JobRecord;
use std::path::Path;
use uuid::Uuid;

pub fn execute_backup(
    ctx: &JobContext,
    job: &mut JobRecord,
    model_id: &str,
    drive_id: &str,
) -> AppResult<()> {
    let settings = ctx.db.get_settings()?;
    let model_with = ctx
        .db
        .get_model(model_id)?
        .ok_or_else(|| AppError::msg(format!("Model not found: {model_id}")))?;
    if model_with.is_offloaded {
        return Err(AppError::msg(
            "Model is offloaded (symlinked to backup storage) and cannot be backed up from source",
        ));
    }
    if !model_with.source_present {
        return Err(AppError::msg("Local model source is missing"));
    }
    let model = model_with.model;

    let (_drive, backup_path) = prepare_backup_path(&ctx.db, drive_id, &model)?;

    ctx.check_cancelled()?;
    std::fs::create_dir_all(&backup_path)?;

    let source = Path::new(&model.primary_path);
    let (_bytes, hashes) = run_copy_with_job_hashed(
        ctx,
        job,
        source,
        &backup_path,
        &model.files,
        settings.verify_hashes,
    )?;
    ctx.check_cancelled()?;
    write_manifest_with_hashes(&backup_path, &model, settings.verify_hashes, &hashes)?;

    ctx.db.upsert_model_backup(
        &Uuid::new_v4().to_string(),
        model_id,
        drive_id,
        &backup_path.to_string_lossy(),
        "backed_up",
    )?;
    Ok(())
}

pub fn run(ctx: &JobContext, job_id: &str, model_id: &str, drive_id: &str) -> AppResult<()> {
    let mut job = new_job(job_id, "backup", model_id, drive_id);
    ctx.db.create_job(&job)?;

    let result = execute_backup(ctx, &mut job, model_id, drive_id);

    match result {
        Ok(()) => ctx.finish_job(&mut job, true, "Backup completed")?,
        Err(e) => {
            let msg = e.to_string();
            ctx.finish_job(&mut job, false, &msg)?;
            return Err(e);
        }
    }
    Ok(())
}
