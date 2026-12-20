//! Pure Rust Android sparse images, liblp super partitions and UEFI GPT.
#![forbid(unsafe_code)]

pub mod gpt;
pub mod sparse;
pub mod super_lp;

pub use gpt::*;
pub use sparse::*;
pub use super_lp::*;

use ck_common::{ensure_parent_dir, CkError, CkResult, ProgressSink};
use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

const BUFFER: usize = 1024 * 1024;

fn overflow() -> CkError {
    CkError::invalid_format("storage", "size or offset overflow")
}
fn add(x: u64, y: u64) -> CkResult<u64> {
    x.checked_add(y).ok_or_else(overflow)
}
fn mul(x: u64, y: u64) -> CkResult<u64> {
    x.checked_mul(y).ok_or_else(overflow)
}

fn report(sink: &dyn ProgressSink, done: u64, total: u64, label: &str) -> CkResult<()> {
    let pct = if total == 0 {
        100.0
    } else {
        100.0 * done as f64 / total as f64
    };
    sink.progress(Some(pct as f32), label);
    sink.check_canceled()
}

// Commit each image only after the entire operation (including checksums) succeeds.
fn output<T>(path: &Path, write: impl FnOnce(&mut File) -> CkResult<T>) -> CkResult<T> {
    ensure_parent_dir(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let result = write(tmp.as_file_mut())?;
    tmp.flush()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(result)
}

struct Extraction {
    name: String,
    // None denotes a dm-zero range.
    ranges: Vec<(Option<u64>, u64)>,
}

fn extract(
    image: &mut sparse::Image,
    src: &Path,
    dir: &Path,
    jobs: Vec<Extraction>,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    let mut total = 0;
    let mut names = HashSet::new();
    let mut paths = Vec::new();
    let source = src.canonicalize()?;
    for job in &jobs {
        let name = &job.name;
        let path = dir.join(format!("{name}.img"));
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit());
        if name.is_empty()
            || name.ends_with(['.', ' '])
            || reserved
            || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || name.chars().any(char::is_control)
            || !names.insert(name.to_lowercase())
            || path.canonicalize().is_ok_and(|p| p == source)
        {
            return Err(CkError::InvalidPath(path));
        }
        for &(offset, len) in &job.ranges {
            if let Some(start) = offset {
                if add(start, len)? > image.len {
                    return Err(CkError::invalid_format("partition", "data outside source"));
                }
            }
            total = add(total, len)?;
        }
        paths.push(path);
    }
    let mut buf = vec![0; BUFFER];
    let mut done = 0;
    for (job, path) in jobs.iter().zip(&paths) {
        sink.check_canceled()?;
        output(path, |out| {
            for &(start, len) in &job.ranges {
                let mut pos = 0;
                while pos < len {
                    sink.check_canceled()?;
                    let n = (len - pos).min(BUFFER as u64) as usize;
                    let data = &mut buf[..n];
                    match start {
                        Some(base) => image.read_at(add(base, pos)?, data)?,
                        None => data.fill(0),
                    }
                    out.write_all(data)?;
                    pos = add(pos, n as u64)?;
                    done = add(done, n as u64)?;
                    report(sink, done, total, &job.name)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(paths)
}
