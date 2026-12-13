use super::directory_models::scan_model_directories;
use super::{expand_tilde, SourceAdapter};
use crate::error::AppResult;
use crate::types::ModelRecord;
use std::path::PathBuf;

pub struct MlxServeAdapter {
    path_override: Option<String>,
}

impl MlxServeAdapter {
    pub fn new(path_override: Option<String>) -> Self {
        Self { path_override }
    }

    pub fn resolve_model_dirs() -> AppResult<Vec<PathBuf>> {
        let mut dirs = Vec::new();

        if let Ok(dir) = std::env::var("MLX_SERVE_MODELS_DIR") {
            if !dir.trim().is_empty() {
                dirs.push(expand_tilde(&dir));
            }
        }
        if let Ok(home_dir) = std::env::var("MLX_SERVE_HOME") {
            if !home_dir.trim().is_empty() {
                let p = expand_tilde(&home_dir);
                let models = p.join("models");
                if models.is_dir() {
                    dirs.push(models);
                } else {
                    dirs.push(p);
                }
            }
        }

        if let Some(home) = dirs::home_dir() {
            let base = home.join(".mlx-serve");
            let models = base.join("models");
            if models.is_dir() {
                dirs.push(models);
            } else if base.is_dir() {
                dirs.push(base);
            } else if dirs.is_empty() {
                dirs.push(models);
            }
        }

        dirs.sort();
        dirs.dedup();
        Ok(dirs)
    }

    fn roots(&self) -> AppResult<Vec<PathBuf>> {
        if let Some(ref p) = self.path_override {
            if !p.trim().is_empty() {
                let expanded = expand_tilde(p);
                let nested = expanded.join("models");
                if nested.is_dir() {
                    return Ok(vec![nested]);
                }
                return Ok(vec![expanded]);
            }
        }
        Self::resolve_model_dirs()
    }
}

impl SourceAdapter for MlxServeAdapter {
    fn id(&self) -> &str {
        "mlx_serve"
    }

    fn resolve_roots(&self) -> AppResult<Vec<PathBuf>> {
        self.roots()
    }

    fn scan(&self) -> AppResult<Vec<ModelRecord>> {
        let roots = self.roots()?;
        if roots.is_empty() {
            return Ok(vec![]);
        }
        scan_model_directories(&roots, "mlx_serve", "mlx_serve:")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn detects_mlx_serve_models_in_models_subdir() {
        let tmp = TempDir::new().unwrap();
        let model_dir = tmp.path().join("models").join("mlx-community").join("Qwen-4bit");
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("model.safetensors"), b"weights").unwrap();
        fs::write(model_dir.join("config.json"), b"{}").unwrap();

        let adapter = MlxServeAdapter::new(Some(tmp.path().to_string_lossy().to_string()));
        let found = adapter.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, "mlx_serve");
        assert_eq!(found[0].display_name, "mlx-community/Qwen-4bit");
    }

    #[test]
    fn detects_mlx_serve_models_directly_under_root() {
        let tmp = TempDir::new().unwrap();
        let model_dir = tmp.path().join("Llama-3-8B-MLX");
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("weights.npz"), b"weights").unwrap();

        let adapter = MlxServeAdapter::new(Some(tmp.path().to_string_lossy().to_string()));
        let found = adapter.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].display_name, "Llama-3-8B-MLX");
    }
}
