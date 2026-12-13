use super::directory_models::scan_model_directories;
use super::{expand_tilde, SourceAdapter};
use crate::error::AppResult;
use crate::types::ModelRecord;
use std::path::PathBuf;

pub struct CustomDirsAdapter {
    custom_dirs: Vec<String>,
}

impl CustomDirsAdapter {
    pub fn new(custom_dirs: Vec<String>) -> Self {
        Self { custom_dirs }
    }

    fn roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = self
            .custom_dirs
            .iter()
            .map(|d| d.trim())
            .filter(|d| !d.is_empty())
            .map(expand_tilde)
            .collect();
        roots.sort();
        roots.dedup();
        roots
    }
}

impl SourceAdapter for CustomDirsAdapter {
    fn id(&self) -> &str {
        "custom"
    }

    fn resolve_roots(&self) -> AppResult<Vec<PathBuf>> {
        Ok(self.roots())
    }

    fn scan(&self) -> AppResult<Vec<ModelRecord>> {
        let roots = self.roots();
        if roots.is_empty() {
            return Ok(vec![]);
        }
        scan_model_directories(&roots, "custom", "custom:")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn scans_multiple_custom_directories() {
        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();

        let m1 = dir_a.path().join("model-a");
        fs::create_dir_all(&m1).unwrap();
        fs::write(m1.join("weights.gguf"), b"a").unwrap();

        let m2 = dir_b.path().join("org").join("model-b");
        fs::create_dir_all(&m2).unwrap();
        fs::write(m2.join("model.safetensors"), b"b").unwrap();

        let adapter = CustomDirsAdapter::new(vec![
            dir_a.path().to_string_lossy().to_string(),
            dir_b.path().to_string_lossy().to_string(),
        ]);
        let found = adapter.scan().unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|m| m.source == "custom"));
    }
}
