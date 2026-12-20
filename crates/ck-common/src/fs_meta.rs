use crate::{write_file_atomic, CkResult};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsConfigEntry {
    pub path: String,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
    pub capabilities: Option<String>,
    pub symlink_target: Option<String>,
}

impl FsConfigEntry {
    pub fn to_line(&self) -> String {
        let mut s = format!("{} {} {} {:04o}", self.path, self.uid, self.gid, self.mode);
        if let Some(cap) = &self.capabilities {
            if !cap.is_empty() {
                s.push(' ');
                s.push_str(cap);
            }
        }
        if let Some(link) = &self.symlink_target {
            if !link.is_empty() {
                s.push(' ');
                s.push_str(link);
            }
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContextEntry {
    pub regex_path: String,
    pub context: String,
}

impl FileContextEntry {
    pub fn to_line(&self) -> String {
        format!("{} {}", self.regex_path, self.context)
    }
}

pub fn parse_fs_config(content: &str) -> Vec<FsConfigEntry> {
    let mut entries = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let uid = parts[1].parse::<u32>().unwrap_or(0);
        let gid = parts[2].parse::<u32>().unwrap_or(0);
        let mode = u32::from_str_radix(parts[3], 8).unwrap_or(0o644);
        let mut capabilities = None;
        let mut symlink_target = None;
        for token in &parts[4..] {
            if token.starts_with("capabilities=") {
                capabilities = Some((*token).to_string());
            } else {
                symlink_target = Some((*token).to_string());
            }
        }
        entries.push(FsConfigEntry {
            path: parts[0].to_string(),
            uid,
            gid,
            mode,
            capabilities,
            symlink_target,
        });
    }
    entries
}

pub fn write_fs_config(path: &Path, entries: &[FsConfigEntry]) -> CkResult<()> {
    let mut out = String::new();
    for e in entries {
        out.push_str(&e.to_line());
        out.push('\n');
    }
    write_file_atomic(path, out.as_bytes())
}

pub fn parse_file_contexts(content: &str) -> Vec<FileContextEntry> {
    let mut entries = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        if let (Some(p), Some(ctx)) = (parts.next(), parts.next()) {
            entries.push(FileContextEntry {
                regex_path: p.to_string(),
                context: ctx.to_string(),
            });
        }
    }
    entries
}

pub fn write_file_contexts(path: &Path, entries: &[FileContextEntry]) -> CkResult<()> {
    let mut out = String::new();
    for e in entries {
        out.push_str(&e.to_line());
        out.push('\n');
    }
    write_file_atomic(path, out.as_bytes())
}

pub fn dedup_lines_preserve_order(input: &str) -> String {
    let mut seen = HashSet::new();
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            out.push_str(trimmed);
            out.push('\n');
        }
    }
    out
}
