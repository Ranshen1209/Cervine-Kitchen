use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use ck_common::{human_bytes, write_file_atomic, CkError, CkResult};
use regex::Regex;
use serde::{Deserialize, Serialize};

// ============================================================================
// 1. Byte Calculator
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ByteCalcResult {
    pub bytes: u64,
    pub aligned4k: u64,
    pub aligned1m: u64,
    pub hex: String,
    pub human: String,
    pub sectors512: u64,
    pub blocks4k: u64,
    pub formatted_table: String,
}

fn unit_multiplier(unit: &str) -> CkResult<u64> {
    match unit.trim().to_ascii_lowercase().as_str() {
        "b" | "byte" | "bytes" => Ok(1),
        "kb" => Ok(1_000),
        "mb" => Ok(1_000_000),
        "gb" => Ok(1_000_000_000),
        "tb" => Ok(1_000_000_000_000),
        "kib" => Ok(1024),
        "mib" => Ok(1024 * 1024),
        "gib" => Ok(1024 * 1024 * 1024),
        "tib" => Ok(1024u64 * 1024 * 1024 * 1024),
        "sectors512" | "sector512" | "sectors" => Ok(512),
        "blocks4k" | "block4k" | "4k" => Ok(4096),
        other => Err(CkError::InvalidArgument(format!(
            "unsupported byte unit '{other}' (expected B, KB, MB, GB, KiB, MiB, GiB, sectors512, blocks4k)"
        ))),
    }
}

fn fmt_float(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as u64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Converts a numeric string and storage unit into byte counts, 4K/1M alignments, hex, and a formatted table.
pub fn calculate_bytes(value: &str, unit: &str) -> CkResult<ByteCalcResult> {
    let mult = unit_multiplier(unit)?;
    let cleaned = value.trim().replace(['_', ','], "");
    if cleaned.is_empty() {
        return Err(CkError::InvalidArgument(
            "value cannot be empty".to_string(),
        ));
    }
    if cleaned.starts_with('-') {
        return Err(CkError::InvalidArgument(
            "value cannot be negative".to_string(),
        ));
    }

    let bytes: u64 = if let Some(hex) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        let raw = u64::from_str_radix(hex, 16)
            .map_err(|_| CkError::InvalidArgument(format!("invalid hex value '{value}'")))?;
        raw.checked_mul(mult)
            .ok_or_else(|| CkError::InvalidArgument("byte calculation overflow".to_string()))?
    } else if !cleaned.contains('.') && !cleaned.contains('e') && !cleaned.contains('E') {
        let raw = cleaned
            .parse::<u64>()
            .map_err(|_| CkError::InvalidArgument(format!("invalid integer value '{value}'")))?;
        raw.checked_mul(mult)
            .ok_or_else(|| CkError::InvalidArgument("byte calculation overflow".to_string()))?
    } else {
        let raw = cleaned
            .parse::<f64>()
            .map_err(|_| CkError::InvalidArgument(format!("invalid numeric value '{value}'")))?;
        if !raw.is_finite() || raw < 0.0 {
            return Err(CkError::InvalidArgument(format!(
                "invalid numeric value '{value}'"
            )));
        }
        let prod = raw * (mult as f64);
        if !prod.is_finite() || prod >= 18_446_744_073_709_551_616.0 {
            return Err(CkError::InvalidArgument(
                "byte calculation overflow".to_string(),
            ));
        }
        prod.round() as u64
    };

    let aligned4k = bytes
        .checked_next_multiple_of(4096)
        .ok_or_else(|| CkError::InvalidArgument("aligned4k overflow".into()))?;
    let aligned1m = bytes
        .checked_next_multiple_of(1024 * 1024)
        .ok_or_else(|| CkError::InvalidArgument("aligned1m overflow".into()))?;
    let hex = format!("0x{bytes:X}");
    let human = human_bytes(bytes);
    let sectors512 = bytes.div_ceil(512);
    let blocks4k = bytes.div_ceil(4096);

    let b_f = bytes as f64;
    let formatted_table = [
        format!("{:<12} {}", "B", bytes),
        format!("{:<12} {}", "Hex", hex),
        format!("{:<12} {}", "KB", fmt_float(b_f / 1_000.0)),
        format!("{:<12} {}", "MB", fmt_float(b_f / 1_000_000.0)),
        format!("{:<12} {}", "GB", fmt_float(b_f / 1_000_000_000.0)),
        format!("{:<12} {}", "KiB", fmt_float(b_f / 1024.0)),
        format!("{:<12} {}", "MiB", fmt_float(b_f / (1024.0 * 1024.0))),
        format!(
            "{:<12} {}",
            "GiB",
            fmt_float(b_f / (1024.0 * 1024.0 * 1024.0))
        ),
        format!("{:<12} {}", "sectors512", sectors512),
        format!("{:<12} {}", "blocks4k", blocks4k),
        format!("{:<12} {} (0x{:X})", "aligned4k", aligned4k, aligned4k),
        format!("{:<12} {} (0x{:X})", "aligned1m", aligned1m, aligned1m),
    ]
    .join("\n");

    Ok(ByteCalcResult {
        bytes,
        aligned4k,
        aligned1m,
        hex,
        human,
        sectors512,
        blocks4k,
        formatted_table,
    })
}

// ============================================================================
// 2. Fstab Editor (AVB & Encryption Disabler)
// ============================================================================

const AVB_PREFIXES: &[&str] = &["avb=", "avb_keys="];
const AVB_EXACT: &[&str] = &["avb", "verify"];

const ENC_PREFIXES: &[&str] = &[
    "fileencryption=",
    "metadata_encryption=",
    "keydirectory=",
    "encryptable=",
    "forceencrypt=",
    "forcefdeorfbe=",
];
const ENC_EXACT: &[&str] = &[
    "forceencrypt",
    "forcecrypt",
    "fsverity",
    "latemount",
    "inlinecrypt",
    "forcefdeorfbe",
    "wrappedkey",
    "encryptable",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FstabEditMode {
    Inspect,
    StripAvb,
    StripEncryption,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FstabEditResult {
    pub changed_lines: usize,
    pub preview: String,
}

fn is_avb_flag(flag: &str) -> bool {
    let lower = flag.trim().to_ascii_lowercase();
    AVB_EXACT.iter().any(|&e| lower == e) || AVB_PREFIXES.iter().any(|&p| lower.starts_with(p))
}

fn is_encryption_flag(flag: &str) -> bool {
    let lower = flag.trim().to_ascii_lowercase();
    ENC_EXACT.iter().any(|&e| lower == e) || ENC_PREFIXES.iter().any(|&p| lower.starts_with(p))
}

/// Splits a line into alternating tokens and their following whitespace while preserving exact spacing.
fn tokenize_preserving_ws(line: &str) -> (&str, Vec<(&str, &str)>) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let leading_ws = &line[..i];
    let mut tokens = Vec::new();

    while i < len {
        let tok_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let tok = &line[tok_start..i];
        let ws_start = i;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let ws = &line[ws_start..i];
        tokens.push((tok, ws));
    }

    (leading_ws, tokens)
}

fn filter_option_column(col: &str, predicate: fn(&str) -> bool) -> (String, bool) {
    let mut kept = Vec::new();
    let mut removed_any = false;

    for raw_flag in col.split(',') {
        let trimmed = raw_flag.trim();
        if trimmed.is_empty() {
            continue;
        }
        if predicate(trimmed) {
            removed_any = true;
        } else {
            kept.push(trimmed);
        }
    }

    if !removed_any {
        return (col.to_string(), false);
    }

    if kept.is_empty() {
        ("defaults".to_string(), true)
    } else {
        (kept.join(","), true)
    }
}

/// Inspects or edits Android `fstab` text, preserving column alignment and comments.
pub fn edit_fstab_text(content: &str, mode: FstabEditMode) -> FstabEditResult {
    if mode == FstabEditMode::Inspect {
        let mut findings = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (_, tokens) = tokenize_preserving_ws(line);
            if tokens.len() < 4 {
                continue;
            }
            let mount_point = tokens[1].0;
            let mut avb_hits = Vec::new();
            let mut enc_hits = Vec::new();
            for &(tok, _) in &tokens[3..] {
                if tok.starts_with('#') {
                    break;
                }
                for flag in tok.split(',') {
                    let f = flag.trim();
                    if is_avb_flag(f) {
                        avb_hits.push(f);
                    }
                    if is_encryption_flag(f) {
                        enc_hits.push(f);
                    }
                }
            }
            if !avb_hits.is_empty() || !enc_hits.is_empty() {
                findings.push(format!(
                    "line {} ({mount_point}): avb=[{}] encryption=[{}]",
                    idx + 1,
                    avb_hits.join(", "),
                    enc_hits.join(", ")
                ));
            }
        }
        let preview = if findings.is_empty() {
            "No AVB or encryption flags found.".to_string()
        } else {
            findings.join("\n")
        };
        return FstabEditResult {
            changed_lines: 0,
            preview,
        };
    }

    let predicate: fn(&str) -> bool = match mode {
        FstabEditMode::StripAvb => is_avb_flag,
        FstabEditMode::StripEncryption => is_encryption_flag,
        FstabEditMode::Inspect => unreachable!(),
    };

    let had_trailing_newline = content.ends_with('\n');
    let line_ending = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    let mut changed_lines = 0usize;
    let mut out_lines = Vec::new();

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out_lines.push(raw_line.to_string());
            continue;
        }

        let (leading_ws, tokens) = tokenize_preserving_ws(raw_line);
        if tokens.len() < 4 {
            out_lines.push(raw_line.to_string());
            continue;
        }

        let mut line_modified = false;
        let mut rebuilt = String::with_capacity(raw_line.len());
        rebuilt.push_str(leading_ws);

        let mut in_inline_comment = false;
        for (col_idx, &(tok, ws)) in tokens.iter().enumerate() {
            if col_idx >= 3 && tok.starts_with('#') {
                in_inline_comment = true;
            }
            if col_idx < 3 || in_inline_comment {
                rebuilt.push_str(tok);
                rebuilt.push_str(ws);
            } else {
                let (new_col, col_changed) = filter_option_column(tok, predicate);
                if col_changed {
                    line_modified = true;
                }
                rebuilt.push_str(&new_col);
                rebuilt.push_str(ws);
            }
        }

        if line_modified {
            changed_lines += 1;
            out_lines.push(rebuilt);
        } else {
            out_lines.push(raw_line.to_string());
        }
    }

    let mut preview = out_lines.join(line_ending);
    if (had_trailing_newline || changed_lines > 0)
        && !preview.is_empty()
        && !preview.ends_with('\n')
    {
        preview.push_str(line_ending);
    }

    FstabEditResult {
        changed_lines,
        preview,
    }
}

/// Inspects or patches an Android `fstab` file on disk (supports `dry_run`).
pub fn edit_fstab_file(
    path: &Path,
    mode: FstabEditMode,
    dry_run: bool,
) -> CkResult<FstabEditResult> {
    if !path.is_file() {
        return Err(CkError::NotFound(format!(
            "fstab file not found: {}",
            path.display()
        )));
    }
    let raw = fs::read(path)?;
    let (content, is_utf8) = match String::from_utf8(raw.clone()) {
        Ok(s) => (s, true),
        Err(_) => (raw.iter().map(|&b| b as char).collect::<String>(), false),
    };

    let result = edit_fstab_text(&content, mode);
    if !dry_run && mode != FstabEditMode::Inspect && result.changed_lines > 0 {
        let out_bytes: Vec<u8> = if is_utf8 {
            result.preview.as_bytes().to_vec()
        } else {
            result.preview.chars().map(|c| c as u8).collect()
        };
        write_file_atomic(path, &out_bytes)?;
    }
    Ok(result)
}

// ============================================================================
// 3. VBMeta Inspector & Flag Patcher
// ============================================================================

const AVB_MAGIC: &[u8; 4] = b"AVB0";
const VBMETA_FLAGS_OFFSET: u64 = 120;
const AVB_VBMETA_IMAGE_HEADER_SIZE: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VbmetaInfo {
    pub magic: String,
    pub libavb_version_major: u32,
    pub libavb_version_minor: u32,
    pub algorithm_type: u32,
    pub rollback_index: u64,
    pub flags: u32,
    pub release_string: String,
    pub hashtree_disabled: bool,
    pub verification_disabled: bool,
}

/// Inspects an Android `vbmeta.img` header, verifying `AVB0` magic and reading header metadata & flags at offset 120.
pub fn inspect_vbmeta(path: &Path) -> CkResult<VbmetaInfo> {
    read_vbmeta(&mut File::open(path)?)
}

fn read_vbmeta(file: &mut File) -> CkResult<VbmetaInfo> {
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < AVB_VBMETA_IMAGE_HEADER_SIZE as u64 {
        return Err(CkError::invalid_format(
            "vbmeta",
            format!("file too small ({file_len} bytes < {AVB_VBMETA_IMAGE_HEADER_SIZE})"),
        ));
    }

    let mut hdr = [0u8; AVB_VBMETA_IMAGE_HEADER_SIZE];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut hdr)?;

    if &hdr[0..4] != AVB_MAGIC {
        return Err(CkError::invalid_format(
            "vbmeta",
            format!("invalid AVB magic: {:02X?}", &hdr[0..4]),
        ));
    }

    let auth_size = u64::from_be_bytes([
        hdr[12], hdr[13], hdr[14], hdr[15], hdr[16], hdr[17], hdr[18], hdr[19],
    ]);
    let aux_size = u64::from_be_bytes([
        hdr[20], hdr[21], hdr[22], hdr[23], hdr[24], hdr[25], hdr[26], hdr[27],
    ]);
    if file_len
        .checked_sub(AVB_VBMETA_IMAGE_HEADER_SIZE as u64)
        .and_then(|n| n.checked_sub(auth_size))
        .and_then(|n| n.checked_sub(aux_size))
        .is_none()
    {
        return Err(CkError::invalid_format(
            "vbmeta",
            "authentication or auxiliary block exceeds image bounds",
        ));
    }
    let libavb_version_major = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let libavb_version_minor = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    let algorithm_type = u32::from_be_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]);
    let rollback_index = u64::from_be_bytes([
        hdr[112], hdr[113], hdr[114], hdr[115], hdr[116], hdr[117], hdr[118], hdr[119],
    ]);
    let flags = u32::from_be_bytes([hdr[120], hdr[121], hdr[122], hdr[123]]);
    let slice = &hdr[128..176];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let release_string = String::from_utf8_lossy(&slice[..end]).trim().to_string();

    Ok(VbmetaInfo {
        magic: "AVB0".to_string(),
        libavb_version_major,
        libavb_version_minor,
        algorithm_type,
        rollback_index,
        flags,
        release_string,
        hashtree_disabled: (flags & 0x01) != 0,
        verification_disabled: (flags & 0x02) != 0,
    })
}

/// Patches the 32-bit big-endian AVB flags field at offset 120 of a `vbmeta.img` file after verifying `AVB0` magic.
pub fn patch_vbmeta_flags(path: &Path, flags: u32) -> CkResult<VbmetaInfo> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    read_vbmeta(&mut file)?;
    file.seek(SeekFrom::Start(VBMETA_FLAGS_OFFSET))?;
    file.write_all(&flags.to_be_bytes())?;
    file.sync_all()?;

    read_vbmeta(&mut file)
}

// ============================================================================
// 4. SELinux Audit Allow & TE-to-CIL Converter
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelinuxAuditResult {
    pub te_rules: String,
    pub cil_rules: String,
    pub rule_count: usize,
}

fn strip_selinux_context(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() >= 3 && (parts[0] == "u" || parts[0] == "system_u" || parts[0] == "user_u") {
        return parts[2].to_string();
    }
    trimmed
        .replace("u:r:", "")
        .replace("u:object_r:", "")
        .replace(":s0", "")
}

/// Parses Android kernel / logcat `avc: denied` lines into deduplicated TE and CIL `allow` rules.
pub fn avc_log_to_rules(avc_log: &str) -> SelinuxAuditResult {
    let avc_re = Regex::new(r"avc:\s+denied").expect("valid static regex");
    let perms_re = Regex::new(r"\{\s*([^}]+?)\s*\}").expect("valid static regex");
    let scontext_re = Regex::new(r"scontext=([^\s]+)").expect("valid static regex");
    let tcontext_re = Regex::new(r"tcontext=([^\s]+)").expect("valid static regex");
    let tclass_re = Regex::new(r"tclass=([^\s]+)").expect("valid static regex");

    let mut merged: BTreeMap<(String, String, String), BTreeSet<String>> = BTreeMap::new();

    for line in avc_log.lines() {
        if !avc_re.is_match(line) || line.contains("untrusted_app") {
            continue;
        }
        let Some(sc) = scontext_re
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| strip_selinux_context(m.as_str()))
        else {
            continue;
        };
        let Some(tc) = tcontext_re
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| strip_selinux_context(m.as_str()))
        else {
            continue;
        };
        let Some(cls) = tclass_re
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
        else {
            continue;
        };
        let Some(perms_raw) = perms_re
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
        else {
            continue;
        };

        if sc.is_empty() || tc.is_empty() || cls.is_empty() {
            continue;
        }

        let entry = merged.entry((sc, tc, cls)).or_default();
        for p in perms_raw.split_whitespace() {
            if !p.is_empty() {
                entry.insert(p.to_string());
            }
        }
    }

    let mut te_lines = Vec::with_capacity(merged.len());
    let mut cil_lines = Vec::with_capacity(merged.len());

    for ((sc, tc, cls), perms) in &merged {
        if perms.is_empty() {
            continue;
        }
        let joined_perms: Vec<&str> = perms.iter().map(String::as_str).collect();
        let perms_str = joined_perms.join(" ");
        te_lines.push(format!("allow {sc} {tc}:{cls} {{ {perms_str} }};"));
        cil_lines.push(format!("(allow {sc} {tc} ({cls} ({perms_str})))"));
    }

    let rule_count = te_lines.len();
    SelinuxAuditResult {
        te_rules: te_lines.join("\n"),
        cil_rules: cil_lines.join("\n"),
        rule_count,
    }
}

/// Converts SELinux `.te` rules (e.g. `allow src tgt:cls { read write };`) into SELinux CIL statements.
pub fn te_to_cil(te_text: &str) -> String {
    let mut cil_lines = Vec::new();

    for raw_line in te_text.lines() {
        let without_comment = raw_line.split('#').next().unwrap_or("").trim();
        if without_comment.is_empty() {
            continue;
        }
        let cleaned = without_comment.trim_end_matches(';').trim();
        // Ensure spaces around braces so `{read write}` splits cleanly
        let spaced = cleaned.replace('{', " { ").replace('}', " } ");
        let parts: Vec<&str> = spaced.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }

        let action = parts[0];
        if !matches!(action, "allow" | "dontaudit" | "auditallow" | "neverallow") {
            continue;
        }
        let source = parts[1];

        let (target, clazz, perm_start) = if let Some((tgt, cls)) = parts[2].split_once(':') {
            if tgt.is_empty() || cls.is_empty() {
                continue;
            }
            (tgt, cls, 3usize)
        } else if parts.len() >= 5 {
            // Also support space-separated `allow src tgt cls { perms }` format
            (parts[2], parts[3], 4usize)
        } else {
            continue;
        };

        let perm_slice = &parts[perm_start..];
        let perms: Vec<&str> = perm_slice
            .iter()
            .copied()
            .filter(|&p| p != "{" && p != "}" && !p.is_empty())
            .collect();
        if perms.is_empty() {
            continue;
        }

        cil_lines.push(format!(
            "({action} {source} {target} ({clazz} ({})))",
            perms.join(" ")
        ));
    }

    cil_lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn byte_calculation_and_each_alignment_report_overflow() {
        for (value, reason) in [
            ("18446744073709551616.0", "byte calculation"),
            ("18446744073709551615", "aligned4k"),
            ("0xfffffffffffff000", "aligned1m"),
        ] {
            assert!(
                matches!(calculate_bytes(value,"B"),Err(CkError::InvalidArgument(msg)) if msg.contains(reason))
            );
        }
        let valid = calculate_bytes("0xfffffffffff00000", "B").unwrap();
        assert_eq!(valid.bytes, valid.aligned1m);
    }

    #[test]
    fn calculate_bytes_conversions_and_alignment() {
        let r = calculate_bytes("1", "MiB").unwrap();
        assert_eq!(r.bytes, 1_048_576);
        assert_eq!(r.aligned4k, 1_048_576);
        assert_eq!(r.aligned1m, 1_048_576);
        assert_eq!(r.hex, "0x100000");
        assert_eq!(r.sectors512, 2048);
        assert_eq!(r.blocks4k, 256);
        assert!(r.formatted_table.contains("MiB"));

        let r2 = calculate_bytes("3", "sectors512").unwrap();
        assert_eq!(r2.bytes, 1536);
        assert_eq!(r2.aligned4k, 4096);
        assert_eq!(r2.aligned1m, 1_048_576);

        let r3 = calculate_bytes("2", "KB").unwrap();
        assert_eq!(r3.bytes, 2000);

        let r4 = calculate_bytes("2", "blocks4k").unwrap();
        assert_eq!(r4.bytes, 8192);

        let r5 = calculate_bytes("0x2000", "B").unwrap();
        assert_eq!(r5.bytes, 8192);

        assert!(calculate_bytes("-5", "MB").is_err());
        assert!(calculate_bytes("10", "invalid_unit").is_err());
    }

    #[test]
    fn edit_fstab_avb_and_encryption_preserves_formatting() {
        let sample = "\
# Android fstab comment
system    /system   ext4    ro,barrier=1    wait,slotselect,avb=vbmeta_system,logical
/dev/block/by-name/vendor  /vendor  erofs  ro  avb,verify,wait
/dev/block/by-name/userdata  /data  f2fs  noatime,nosuid,nodev,inlinecrypt  latemount,wait,check,fileencryption=aes-256-xts:aes-256-cts:v2,keydirectory=/metadata/vold/metadata_encryption,quota
/dev/block/by-name/misc  /misc  emmc  defaults  verify
";

        let inspect = edit_fstab_text(sample, FstabEditMode::Inspect);
        assert_eq!(inspect.changed_lines, 0);
        assert!(inspect.preview.contains("avb=vbmeta_system"));
        assert!(inspect.preview.contains("fileencryption="));

        let avb = edit_fstab_text(sample, FstabEditMode::StripAvb);
        assert_eq!(avb.changed_lines, 3);
        assert!(avb.preview.contains("# Android fstab comment"));
        assert!(avb
            .preview
            .contains("system    /system   ext4    ro,barrier=1    wait,slotselect,logical"));
        assert!(avb
            .preview
            .contains("/dev/block/by-name/vendor  /vendor  erofs  ro  wait"));
        assert!(avb
            .preview
            .contains("/dev/block/by-name/misc  /misc  emmc  defaults  defaults"));

        let enc = edit_fstab_text(sample, FstabEditMode::StripEncryption);
        assert_eq!(enc.changed_lines, 1);
        assert!(enc.preview.contains(
            "/dev/block/by-name/userdata  /data  f2fs  noatime,nosuid,nodev  wait,check,quota"
        ));
        assert!(!enc.preview.contains("inlinecrypt"));
        assert!(!enc.preview.contains("fileencryption"));
        assert!(!enc.preview.contains("latemount"));
    }

    #[test]
    fn edit_fstab_file_dry_run_and_apply() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fstab.qcom");
        let original = "system /system ext4 ro wait,avb=vbmeta\n";
        fs::write(&path, original).unwrap();

        let dry = edit_fstab_file(&path, FstabEditMode::StripAvb, true).unwrap();
        assert_eq!(dry.changed_lines, 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        let applied = edit_fstab_file(&path, FstabEditMode::StripAvb, false).unwrap();
        assert_eq!(applied.changed_lines, 1);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "system /system ext4 ro wait\n"
        );
    }

    #[test]
    fn vbmeta_requires_complete_header_and_bounded_blocks_before_writes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bad.img");
        for (len, auth, aux) in [
            (124, 0u64, 0u64),
            (255, 0, 0),
            (256, 64, 0),
            (320, 64, 64),
            (320, 64, u64::MAX),
        ] {
            let mut img = vec![0; len];
            img[..4].copy_from_slice(b"AVB0");
            img[12..20].copy_from_slice(&auth.to_be_bytes());
            img[20..28].copy_from_slice(&aux.to_be_bytes());
            fs::write(&path, &img).unwrap();
            assert!(matches!(
                inspect_vbmeta(&path),
                Err(CkError::InvalidFormat { .. })
            ));
            assert!(matches!(
                patch_vbmeta_flags(&path, 3),
                Err(CkError::InvalidFormat { .. })
            ));
            assert_eq!(fs::read(&path).unwrap(), img);
        }
    }

    #[test]
    fn vbmeta_inspect_and_patch_flags() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("vbmeta.img");

        let mut img = vec![0u8; 256];
        img[0..4].copy_from_slice(b"AVB0");
        img[4..8].copy_from_slice(&1u32.to_be_bytes());
        img[8..12].copy_from_slice(&2u32.to_be_bytes());
        img[28..32].copy_from_slice(&2u32.to_be_bytes()); // SHA256_RSA4096
        img[112..120].copy_from_slice(&7u64.to_be_bytes());
        img[120..124].copy_from_slice(&0u32.to_be_bytes());
        img[128..139].copy_from_slice(b"avbtool 1.2");
        fs::write(&path, &img).unwrap();

        let info = inspect_vbmeta(&path).unwrap();
        assert_eq!(info.magic, "AVB0");
        assert_eq!(info.libavb_version_major, 1);
        assert_eq!(info.libavb_version_minor, 2);
        assert_eq!(info.rollback_index, 7);
        assert_eq!(info.flags, 0);
        assert_eq!(info.release_string, "avbtool 1.2");
        assert!(!info.hashtree_disabled);
        assert!(!info.verification_disabled);

        let patched = patch_vbmeta_flags(&path, 3).unwrap();
        assert_eq!(patched.flags, 3);
        assert!(patched.hashtree_disabled);
        assert!(patched.verification_disabled);

        // Verify raw bytes at offset 120..124 are big-endian 3
        let raw = fs::read(&path).unwrap();
        assert_eq!(&raw[120..124], &[0, 0, 0, 3]);

        // Bad magic should fail cleanly
        let bad_path = dir.path().join("bad.img");
        fs::write(&bad_path, vec![0u8; 256]).unwrap();
        assert!(inspect_vbmeta(&bad_path).is_err());
    }

    #[test]
    fn selinux_avc_to_rules_and_te_to_cil() {
        let log = r#"
[   12.345] audit: type=1400 avc:  denied  { read } for pid=100 comm="init" scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file permissive=1
[   12.346] audit: type=1400 avc:  denied  { open getattr } for pid=100 comm="init" scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file permissive=1
[   12.347] audit: type=1400 avc:  denied  { read } for pid=200 comm="app" scontext=u:r:untrusted_app:s0:c10 tcontext=u:object_r:system_file:s0 tclass=file permissive=0
"#;
        let res = avc_log_to_rules(log);
        assert_eq!(res.rule_count, 1);
        assert_eq!(
            res.te_rules,
            "allow init vendor_file:file { getattr open read };"
        );
        assert_eq!(
            res.cil_rules,
            "(allow init vendor_file (file (getattr open read)))"
        );

        let cil = te_to_cil(
            "# comment\nallow init vendor_file:file { getattr open read };\nallow system_server tmpfs:dir search;\n",
        );
        assert_eq!(
            cil,
            "(allow init vendor_file (file (getattr open read)))\n(allow system_server tmpfs (dir (search)))"
        );
    }
}
