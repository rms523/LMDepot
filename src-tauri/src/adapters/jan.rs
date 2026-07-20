use super::directory_models::scan_model_directories;
use super::SourceAdapter;
use crate::error::{AppError, AppResult};
use crate::types::ModelRecord;
use std::path::{Path, PathBuf};

pub struct JanAdapter {
    path_override: Option<String>,
}

impl JanAdapter {
    pub fn new(path_override: Option<String>) -> Self {
        Self { path_override }
    }

    /// Jan's active data directory (models under `llamacpp/models/` and `mlx/models/`).
    pub fn resolve_data_dir() -> AppResult<PathBuf> {
        if let Ok(dir) = std::env::var("JAN_DATA_DIR") {
            if !dir.is_empty() {
                return Ok(Self::normalize_data_dir(PathBuf::from(dir)));
            }
        }

        if let Some(home) = dirs::home_dir() {
            let candidates = if cfg!(target_os = "macos") {
                vec![
                    home.join("Library")
                        .join("Application Support")
                        .join("Jan")
                        .join("data"),
                    home.join("Library")
                        .join("Application Support")
                        .join("jan")
                        .join("data"),
                    home.join("Library")
                        .join("Application Support")
                        .join("Jan"),
                    home.join("Library")
                        .join("Application Support")
                        .join("jan"),
                ]
            } else if cfg!(target_os = "windows") {
                let mut paths = Vec::new();
                if let Ok(appdata) = std::env::var("APPDATA") {
                    let appdata = PathBuf::from(appdata);
                    paths.push(appdata.join("Jan").join("data"));
                    paths.push(appdata.join("jan").join("data"));
                    paths.push(appdata.join("Jan"));
                    paths.push(appdata.join("jan"));
                }
                paths.push(home.join("AppData").join("Roaming").join("Jan").join("data"));
                paths.push(home.join("AppData").join("Roaming").join("jan"));
                paths
            } else {
                vec![
                    home.join(".local").join("share").join("Jan").join("data"),
                    home.join(".local").join("share").join("jan").join("data"),
                    home.join(".config").join("Jan").join("data"),
                    home.join(".config").join("jan").join("data"),
                ]
            };

            for candidate in candidates {
                if candidate.exists() {
                    return Ok(Self::normalize_data_dir(candidate));
                }
            }

            return Ok(
                home.join("Library")
                    .join("Application Support")
                    .join("Jan")
                    .join("data"),
            );
        }

        Err(AppError::msg("Could not resolve Jan data directory"))
    }

    /// If the path is the Jan app root (`.../Jan`), descend into `data/` when present.
    fn normalize_data_dir(path: PathBuf) -> PathBuf {
        if Self::looks_like_data_dir(&path) {
            return path;
        }
        let data = path.join("data");
        if data.is_dir() {
            return data;
        }
        path
    }

    fn looks_like_data_dir(path: &Path) -> bool {
        path.join("llamacpp").is_dir()
            || path.join("mlx").is_dir()
            || path.join("threads").is_dir()
            || path.join("assistants").is_dir()
    }

    fn model_roots(&self) -> AppResult<Vec<PathBuf>> {
        let data_dir = if let Some(ref p) = self.path_override {
            if !p.is_empty() {
                Self::normalize_data_dir(PathBuf::from(p))
            } else {
                Self::resolve_data_dir()?
            }
        } else {
            Self::resolve_data_dir()?
        };

        let mut roots = vec![
            data_dir.join("llamacpp").join("models"),
            data_dir.join("mlx").join("models"),
            data_dir.join("models"),
        ];
        roots.retain(|p| p.is_dir());
        if roots.is_empty() {
            // Still scan default engine paths after a fresh install / mid-download.
            roots.push(data_dir.join("llamacpp").join("models"));
            roots.push(data_dir.join("mlx").join("models"));
        }
        Ok(roots)
    }
}

impl SourceAdapter for JanAdapter {
    fn id(&self) -> &str {
        "jan"
    }

    fn resolve_roots(&self) -> AppResult<Vec<PathBuf>> {
        self.model_roots()
    }

    fn scan(&self) -> AppResult<Vec<ModelRecord>> {
        scan_model_directories(&self.model_roots()?, "jan", "jan:")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn normalize_descends_into_data_subdirectory() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        let models = data.join("llamacpp").join("models").join("org").join("demo");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("model.gguf"), b"gguf").unwrap();

        let resolved = JanAdapter::normalize_data_dir(tmp.path().to_path_buf());
        assert_eq!(resolved, data);

        let adapter = JanAdapter::new(Some(tmp.path().to_string_lossy().to_string()));
        let found = adapter.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, "jan");
    }

    #[test]
    fn finds_gguf_under_llamacpp_models() {
        let tmp = TempDir::new().unwrap();
        let models = tmp
            .path()
            .join("llamacpp")
            .join("models")
            .join("janhq")
            .join("Demo-Model");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("model.gguf"), b"gguf").unwrap();

        let adapter = JanAdapter::new(Some(tmp.path().to_string_lossy().to_string()));
        let found = adapter.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].display_name.contains("Demo-Model"));
    }
}
