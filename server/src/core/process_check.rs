use crate::error::{AppError, AppResult};
use crate::types::RunningAppsCheck;
use std::process::Command;

const LM_STUDIO_NAMES: &[&str] = &["lm studio", "lm-studio", "lmstudio"];
/// Apps that may hold locks on the Hugging Face Hub cache directory.
const HF_CACHE_APP_NAMES: &[&str] = &["unsloth", "unsloth studio", "huggingface-cli", "hf"];
const OMLX_NAMES: &[&str] = &["omlx"];
const OLLAMA_NAMES: &[&str] = &["ollama"];
const JAN_NAMES: &[&str] = &["jan", "jan-app"];
const MLX_SERVE_NAMES: &[&str] = &["mlx-serve", "mlx_serve"];

fn running_process_names() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let Ok(out) = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output() else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines()
            .filter_map(|line| {
                let first = line.split(',').next()?.trim().trim_matches('"');
                let lower = first.to_lowercase();
                Some(lower.strip_suffix(".exe").unwrap_or(&lower).to_string())
            })
            .filter(|s| !s.is_empty())
            .collect()
    }

    #[cfg(not(target_os = "windows"))]
    {
        let Ok(out) = Command::new("ps").args(["-A", "-o", "comm="]).output() else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines()
            .map(|line| {
                let trimmed = line.trim();
                let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
                base.to_lowercase()
            })
            .filter(|s| !s.is_empty())
            .collect()
    }
}

fn any_matches(processes: &[String], targets: &[&str]) -> bool {
    processes.iter().any(|proc_name| {
        targets.iter().any(|target| {
            proc_name == target
                || proc_name.starts_with(&format!("{target} "))
                || proc_name.starts_with(&format!("{target}-"))
                || proc_name.starts_with(&format!("{target}_"))
        })
    })
}

pub fn check_running_apps() -> RunningAppsCheck {
    let procs = running_process_names();
    RunningAppsCheck {
        lmstudio_running: any_matches(&procs, LM_STUDIO_NAMES),
        huggingface_running: any_matches(&procs, HF_CACHE_APP_NAMES),
        omlx_running: any_matches(&procs, OMLX_NAMES),
        ollama_running: any_matches(&procs, OLLAMA_NAMES),
        jan_running: any_matches(&procs, JAN_NAMES),
        mlx_serve_running: any_matches(&procs, MLX_SERVE_NAMES),
    }
}

pub fn validate_source_app_not_running(warn: bool, source: &str) -> AppResult<()> {
    if !warn {
        return Ok(());
    }
    let check = check_running_apps();
    let running_name = match source {
        "lmstudio" if check.lmstudio_running => Some("LM Studio"),
        "huggingface" | "unsloth" if check.huggingface_running => Some("Hugging Face"),
        "omlx" if check.omlx_running => Some("oMLX"),
        "ollama" if check.ollama_running => Some("Ollama"),
        "jan" if check.jan_running => Some("Jan"),
        "mlx_serve" if check.mlx_serve_running => Some("mlx-serve"),
        _ => None,
    };
    if let Some(app) = running_name {
        return Err(AppError::msg(format!(
            "{app} is running. Close it before destructive operations or disable the warning in Settings."
        )));
    }
    Ok(())
}

pub fn validate_apps_not_running(warn: bool) -> AppResult<()> {
    if !warn {
        return Ok(());
    }
    let check = check_running_apps();
    let mut apps = Vec::new();
    if check.lmstudio_running {
        apps.push("LM Studio");
    }
    if check.huggingface_running {
        apps.push("Hugging Face");
    }
    if check.omlx_running {
        apps.push("oMLX");
    }
    if check.ollama_running {
        apps.push("Ollama");
    }
    if check.jan_running {
        apps.push("Jan");
    }
    if check.mlx_serve_running {
        apps.push("mlx-serve");
    }
    if apps.is_empty() {
        return Ok(());
    }
    Err(AppError::msg(format!(
        "{} is running. Close it before destructive operations or disable the warning in Settings.",
        apps.join(", ")
    )))
}
