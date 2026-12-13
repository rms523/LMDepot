use crate::error::{AppError, AppResult};
use crate::types::ModelFileRecord;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use walkdir::WalkDir;

const CHUNK_SIZE: usize = 4 * 1024 * 1024; // 4 MB read/write chunks

pub struct CopyProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current_file: String,
}

pub fn compute_total_bytes(files: &[ModelFileRecord]) -> u64 {
    files.iter().map(|f| f.size).sum()
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    false
}

pub fn copy_file_with_progress<F, S>(
    src: &Path,
    dst: &Path,
    on_progress: Option<F>,
    should_stop: &mut S,
) -> AppResult<u64>
where
    F: FnMut(u64),
    S: FnMut() -> AppResult<()>,
{
    let mut buffer = Vec::new();
    let (copied, _) = copy_file_inner(src, dst, &mut buffer, false, on_progress, should_stop)?;
    Ok(copied)
}

fn copy_file_inner<F, S>(
    src: &Path,
    dst: &Path,
    buffer: &mut Vec<u8>,
    compute_hash: bool,
    mut on_progress: Option<F>,
    should_stop: &mut S,
) -> AppResult<(u64, Option<String>)>
where
    F: FnMut(u64),
    S: FnMut() -> AppResult<()>,
{
    should_stop()?;
    if is_same_file(src, dst) {
        return Err(AppError::msg(format!(
            "Refusing to copy file onto itself: {}",
            src.display()
        )));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }

    let src_meta = fs::metadata(src)?;
    let src_size = src_meta.len();

    if dst.exists() {
        let dst_meta = fs::metadata(dst)?;
        if dst_meta.len() == src_size {
            if let (Ok(sm), Ok(dm)) = (src_meta.modified(), dst_meta.modified()) {
                if sm <= dm {
                    if let Some(ref mut cb) = on_progress {
                        cb(src_size);
                    }
                    let hash = if compute_hash {
                        Some(hash_file(dst)?)
                    } else {
                        None
                    };
                    return Ok((src_size, hash));
                }
            }
        }
    }

    let buf_len = src_size.clamp(8 * 1024, CHUNK_SIZE as u64) as usize;
    if buffer.len() < buf_len {
        buffer.resize(buf_len, 0u8);
    }

    // Write to a sibling temp file and rename atomically on completion so cancelled
    // or interrupted copies never leave half-written files behind.
    let tmp_name = format!(
        ".{}.lmdepot.tmp",
        dst.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
    );
    let tmp_path = dst.with_file_name(tmp_name);

    let mut src_file = File::open(src)?;
    let mut dst_file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp_path)?;

    let mut hasher = if compute_hash {
        Some(Sha256::new())
    } else {
        None
    };

    let mut copied = 0u64;
    let copy_res = (|| -> AppResult<()> {
        loop {
            should_stop()?;
            let n = src_file.read(&mut buffer[..buf_len])?;
            if n == 0 {
                break;
            }
            dst_file.write_all(&buffer[..n])?;
            if let Some(ref mut h) = hasher {
                h.update(&buffer[..n]);
            }
            copied += n as u64;
            if let Some(ref mut cb) = on_progress {
                cb(copied);
            }
        }
        dst_file.sync_all()?;
        Ok(())
    })();

    drop(dst_file);

    if let Err(e) = copy_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    if let Err(e) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    let hash = hasher.map(|h| hex::encode(h.finalize()));
    Ok((copied, hash))
}

pub fn copy_model_files(
    source_root: &Path,
    dest_root: &Path,
    files: &[ModelFileRecord],
    should_stop: impl FnMut() -> AppResult<()>,
    progress: impl FnMut(CopyProgress),
) -> AppResult<u64> {
    let (bytes, _) = copy_model_files_hashed(source_root, dest_root, files, false, should_stop, progress)?;
    Ok(bytes)
}

pub fn copy_model_files_hashed(
    source_root: &Path,
    dest_root: &Path,
    files: &[ModelFileRecord],
    compute_hashes: bool,
    mut should_stop: impl FnMut() -> AppResult<()>,
    mut progress: impl FnMut(CopyProgress),
) -> AppResult<(u64, std::collections::HashMap<String, String>)> {
    let total = compute_total_bytes(files);
    let mut bytes_done = 0u64;
    let mut buffer = Vec::new();
    let mut hashes = std::collections::HashMap::new();

    for file in files {
        should_stop()?;
        let src = source_root.join(&file.relative_path);
        let dst = dest_root.join(&file.relative_path);

        if !src.exists() {
            return Err(AppError::msg(format!(
                "Source file missing: {}",
                src.display()
            )));
        }

        let file_start = bytes_done;
        let current_file = file.relative_path.clone();

        progress(CopyProgress {
            bytes_done,
            bytes_total: total,
            current_file: current_file.clone(),
        });

        let (copied, hash) = copy_file_inner(
            &src,
            &dst,
            &mut buffer,
            compute_hashes,
            Some(|chunk| {
                progress(CopyProgress {
                    bytes_done: file_start + chunk,
                    bytes_total: total,
                    current_file: current_file.clone(),
                });
            }),
            &mut should_stop,
        )?;
        if let Some(h) = hash {
            hashes.insert(file.relative_path.clone(), h);
        }
        bytes_done += copied;

        progress(CopyProgress {
            bytes_done,
            bytes_total: total,
            current_file,
        });
    }

    Ok((bytes_done, hashes))
}

pub fn hash_file(path: &Path) -> AppResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK_SIZE];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn remove_dir_all(path: &Path) -> AppResult<()> {
    remove_file_or_dir(path)
}

pub fn remove_file_or_dir(path: &Path) -> AppResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        #[cfg(windows)]
        {
            if fs::remove_file(path).is_err() {
                fs::remove_dir(path)?;
            }
        }
        #[cfg(not(windows))]
        {
            fs::remove_file(path)?;
        }
    } else if meta.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(unix)]
pub fn create_symlink(target: &Path, link: &Path) -> AppResult<()> {
    use std::os::unix::fs::symlink;
    if link.exists() || link.symlink_metadata().is_ok() {
        remove_file_or_dir(link)?;
    }
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    symlink(target, link)?;
    Ok(())
}

#[cfg(windows)]
pub fn create_symlink(target: &Path, link: &Path) -> AppResult<()> {
    use std::os::windows::fs::symlink_dir;
    if link.exists() || link.symlink_metadata().is_ok() {
        remove_file_or_dir(link)?;
    }
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    symlink_dir(target, link)?;
    Ok(())
}

pub fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn move_dir(src: &Path, dst: &Path) -> AppResult<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        return Err(AppError::msg(format!(
            "Destination already exists: {}",
            dst.display()
        )));
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device_rename_error(&e) => {
            copy_dir_all(src, dst)?;
            remove_dir_all(src)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

fn is_cross_device_rename_error(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(18) // EXDEV
    }
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(17) // ERROR_NOT_SAME_DEVICE
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = err;
        false
    }
}

/// Recursive directory copy used when rename cannot cross mount points.
pub fn copy_dir_all(src: &Path, dst: &Path) -> AppResult<()> {
    if !src.is_dir() {
        return Err(AppError::msg(format!("Not a directory: {}", src.display())));
    }
    for entry in WalkDir::new(src).follow_links(true).into_iter() {
        let entry = entry.map_err(|e| AppError::msg(e.to_string()))?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| AppError::msg(e.to_string()))?;
        let target = dst.join(rel);
        let ft = entry.file_type();
        if ft.is_dir() {
            fs::create_dir_all(&target)?;
        } else if ft.is_file() || ft.is_symlink() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut noop = || Ok(());
            copy_file_with_progress(&entry.path(), &target, None::<fn(u64)>, &mut noop)?;
        }
    }
    Ok(())
}
