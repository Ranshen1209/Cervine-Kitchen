//! Android OTA archive inspection, extraction and block image conversion.
#![forbid(unsafe_code)]
pub mod payload;
pub mod rangelib;
pub mod sdat;

pub use payload::*;
pub use rangelib::RangeSet;
pub use sdat::*;

use ck_common::{ensure_parent_dir, CkError, CkResult};
use std::path::Path;
use tempfile::NamedTempFile;

fn check_name(name: &str) -> CkResult<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if stem.is_empty()
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        || matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        return Err(CkError::InvalidPath(name.into()));
    }
    Ok(())
}

fn staging_file(path: &Path) -> CkResult<NamedTempFile> {
    ensure_parent_dir(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(NamedTempFile::new_in(parent)?)
}

fn publish(file: NamedTempFile, path: &Path) -> CkResult<()> {
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
