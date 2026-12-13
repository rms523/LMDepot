use super::{
    files_needing_sync_in_dir, new_job, prepare_backup_path, read_manifest,
    run_copy_with_job_hashed, write_manifest_with_hashes, JobContext,
};
use crate::error::{AppError, AppResult};
use crate::types::JobRecord;
use std::collections::HashMap;
use std::path::Path;
use uuid::Uuid;

pub fn execute_sync(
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
            "Model is offloaded (symlinked to backup storage) and cannot be synced from source",
        ));
    }
    if !model_with.source_present {
        return Err(AppError::msg("Local model source is missing"));
    }
    let model = model_with.model;

    let (_drive, backup_path) = prepare_backup_path(&ctx.db, drive_id, &model)?;
    let source = Path::new(&model.primary_path);

    ctx.check_cancelled()?;

    let mut preserved_hashes: HashMap<String, String> = HashMap::new();
    let to_copy = if backup_path.join("model.manifest.json").exists() {
        let manifest = read_manifest(&backup_path)?;
        for f in &manifest.files {
            if let Some(ref h) = f.sha256 {
                preserved_hashes.insert(f.relative_path.clone(), h.clone());
            }
        }
        let needs = files_needing_sync_in_dir(&model, &manifest, Some(&backup_path));
        if needs.is_empty() {
            ctx.db.upsert_model_backup(
                &Uuid::new_v4().to_string(),
                model_id,
                drive_id,
                &backup_path.to_string_lossy(),
                "backed_up",
            )?;
            return Ok(());
        }
        needs
    } else {
        std::fs::create_dir_all(&backup_path)?;
        model.files.clone()
    };

    let (_bytes, new_hashes) = run_copy_with_job_hashed(
        ctx,
        job,
        source,
        &backup_path,
        &to_copy,
        settings.verify_hashes,
    )?;
    for (k, v) in new_hashes {
        preserved_hashes.insert(k, v);
    }
    ctx.check_cancelled()?;
    write_manifest_with_hashes(&backup_path, &model, settings.verify_hashes, &preserved_hashes)?;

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
    let mut job = new_job(job_id, "sync", model_id, drive_id);
    ctx.db.create_job(&job)?;

    let result = execute_sync(ctx, &mut job, model_id, drive_id);

    match result {
        Ok(()) => ctx.finish_job(&mut job, true, "Sync completed")?,
        Err(e) => {
            let msg = e.to_string();
            ctx.finish_job(&mut job, false, &msg)?;
            return Err(e);
        }
    }
    Ok(())
}
