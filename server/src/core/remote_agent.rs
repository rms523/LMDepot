use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::types::{HealthResponse, MachineRecord, ModelRecord};
use std::time::Duration;

fn normalize_base_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

fn build_client(timeout_secs: u64) -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| AppError::msg(format!("HTTP client error: {e}")))
}

pub async fn check_health(endpoint_url: &str, token: Option<&str>) -> AppResult<HealthResponse> {
    let base = normalize_base_url(endpoint_url);
    let client = build_client(10)?;
    let mut req = client.get(format!("{base}/api/health"));
    if let Some(t) = token.filter(|t| !t.trim().is_empty()) {
        req = req.bearer_auth(t.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| AppError::msg(format!("Failed to reach {base}: {e}")))?;
    if !resp.status().is_success() {
        return Err(AppError::msg(format!(
            "Remote agent returned HTTP {}",
            resp.status()
        )));
    }
    resp.json::<HealthResponse>()
        .await
        .map_err(|e| AppError::msg(format!("Invalid health response: {e}")))
}

pub async fn scan_remote_machine(machine: &MachineRecord) -> AppResult<Vec<ModelRecord>> {
    let base = normalize_base_url(&machine.endpoint_url);
    let client = build_client(120)?;
    let mut req = client.post(format!("{base}/api/models/rescan?local_only=true"));
    if let Some(t) = machine.auth_token.as_deref().filter(|t| !t.trim().is_empty()) {
        req = req.bearer_auth(t.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| AppError::msg(format!("Failed to scan {}: {e}", machine.name)))?;
    if !resp.status().is_success() {
        return Err(AppError::msg(format!(
            "Remote scan on {} failed with HTTP {}",
            machine.name,
            resp.status()
        )));
    }
    let mut models = resp
        .json::<Vec<ModelRecord>>()
        .await
        .map_err(|e| AppError::msg(format!("Invalid scan response from {}: {e}", machine.name)))?;

    for m in &mut models {
        m.id = format!("@{}:{}", machine.id, m.id);
        m.machine_id = machine.id.clone();
    }
    Ok(models)
}

pub async fn scan_machine_and_persist(
    db: &Database,
    machine: &MachineRecord,
) -> AppResult<Vec<ModelRecord>> {
    match check_health(&machine.endpoint_url, machine.auth_token.as_deref()).await {
        Ok(h) => {
            let _ = db.update_machine_status(&machine.id, Some(&h.os), Some(&h.arch), true);
        }
        Err(e) => {
            let _ = db.update_machine_status(&machine.id, None, None, false);
            return Err(e);
        }
    }

    let models = scan_remote_machine(machine).await?;
    let ids: Vec<String> = models.iter().map(|m| m.id.clone()).collect();
    db.upsert_models(&models)?;
    db.remove_stale_models_for_machine(&machine.id, &ids)?;
    Ok(models)
}
