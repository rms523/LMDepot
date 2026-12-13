use super::{collect_files, is_weight_file};
use crate::error::AppResult;
use crate::types::ModelRecord;
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const SKIP_DIRS: &[&str] = &["_active", "_archive", ".cache", ".locks", ".git"];

fn is_skipped_dir_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| SKIP_DIRS.contains(&n))
        .unwrap_or(false)
}

/// Returns true if `dir` directly contains at least one model weight file (following file symlinks).
fn dir_directly_has_weights(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if is_weight_file(name) {
                return true;
            }
        }
    }
    false
}

/// Scan one or more roots for model directories (LM Studio, OMLX, Jan, mlx-serve, custom, etc.).
pub fn scan_model_directories(
    models_roots: &[PathBuf],
    source: &str,
    id_prefix: &str,
) -> AppResult<Vec<ModelRecord>> {
    let scanned_at = Utc::now().to_rfc3339();
    let mut by_id: HashMap<String, ModelRecord> = HashMap::new();

    for models_root in models_roots {
        if !models_root.exists() {
            continue;
        }

        // Single pass: collect directories that directly contain weight files.
        // Skip hidden/internal folders via filter_entry so we don't descend into them.
        let mut weight_dirs: HashSet<PathBuf> = HashSet::new();

        for entry in WalkDir::new(models_root)
            .min_depth(1)
            .max_depth(6)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                if e.file_type().is_dir() && is_skipped_dir_name(e.path()) {
                    return false;
                }
                true
            })
            .filter_map(|e| e.ok())
        {
            let ft = entry.file_type();
            let path = entry.path();

            // Offloaded model directory (symlink pointing to a directory on external drive).
            if ft.is_symlink() && path.is_dir() {
                if !is_skipped_dir_name(path) && dir_directly_has_weights(path) {
                    weight_dirs.insert(path.to_path_buf());
                }
                continue;
            }

            if !ft.is_file() && !ft.is_symlink() {
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !is_weight_file(name) {
                continue;
            }
            if let Some(parent) = path.parent() {
                if parent != models_root.as_path() {
                    weight_dirs.insert(parent.to_path_buf());
                } else {
                    // Loose weight file directly inside models_root: treat models_root itself only
                    // if no subdirectories exist, otherwise skip so we don't swallow the whole root.
                    weight_dirs.insert(models_root.to_path_buf());
                }
            }
        }

        // Sort shallowest first so parent model dirs (e.g. org/model) win over nested
        // weight subfolders (e.g. org/model/vision_encoder) rather than being evicted.
        let mut sorted: Vec<PathBuf> = weight_dirs.into_iter().collect();
        sorted.sort_by_key(|p| (p.components().count(), p.clone()));

        let mut candidate_dirs: Vec<PathBuf> = Vec::new();
        for dir in sorted {
            if dir == models_root.as_path() && candidate_dirs.iter().any(|c| c != models_root) {
                continue;
            }
            if candidate_dirs
                .iter()
                .any(|ancestor| ancestor != models_root.as_path() && dir.starts_with(ancestor))
            {
                continue;
            }
            candidate_dirs.push(dir);
        }

        // If both models_root and child model dirs were found, drop models_root.
        if candidate_dirs.len() > 1 {
            candidate_dirs.retain(|d| d != models_root.as_path());
        }

        for dir in candidate_dirs {
            let rel = if dir == models_root.as_path() {
                dir.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "models".to_string())
            } else {
                dir.strip_prefix(models_root)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| {
                        dir.file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default()
                    })
            };

            let display_name = rel.replace('\\', "/");
            if display_name.is_empty() {
                continue;
            }
            let id = format!("{id_prefix}{display_name}");
            let (total_bytes, file_count, files) = collect_files(&dir)?;

            if file_count == 0 {
                continue;
            }

            by_id.insert(
                id.clone(),
                ModelRecord {
                    id,
                    display_name,
                    source: source.to_string(),
                    primary_path: dir.to_string_lossy().to_string(),
                    total_bytes,
                    file_count,
                    scanned_at: scanned_at.clone(),
                    revision: None,
                    machine_id: "local".to_string(),
                    files,
                },
            );
        }
    }

    let mut models: Vec<ModelRecord> = by_id.into_values().collect();
    models.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn finds_nested_gguf_directory() {
        let tmp = TempDir::new().unwrap();
        let model_dir = tmp.path().join("org").join("demo-model");
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("model.gguf"), b"fake").unwrap();

        let found = scan_model_directories(&[tmp.path().to_path_buf()], "test", "test:").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].display_name, "org/demo-model");
    }

    #[test]
    fn keeps_parent_model_when_subfolder_also_has_weights() {
        let tmp = TempDir::new().unwrap();
        let model_dir = tmp.path().join("org").join("vlm-model");
        let sub_dir = model_dir.join("vision");
        fs::create_dir_all(&sub_dir).unwrap();
        fs::write(model_dir.join("model.safetensors"), b"weights").unwrap();
        fs::write(sub_dir.join("mmproj.bin"), b"vision").unwrap();

        let found = scan_model_directories(&[tmp.path().to_path_buf()], "test", "test:").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].display_name, "org/vlm-model");
        assert_eq!(found[0].file_count, 2);
    }

    #[test]
    fn ignores_config_only_directories() {
        let tmp = TempDir::new().unwrap();
        let cfg_dir = tmp.path().join("not-a-model");
        fs::create_dir_all(&cfg_dir).unwrap();
        fs::write(cfg_dir.join("config.json"), b"{}").unwrap();

        let found = scan_model_directories(&[tmp.path().to_path_buf()], "test", "test:").unwrap();
        assert!(found.is_empty());
    }
}
