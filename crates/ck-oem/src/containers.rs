use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use byteorder::{LittleEndian, ReadBytesExt};
use bzip2::read::MultiBzDecoder;
use ck_common::io_util::{persist_temp_file, temp_file_for};
use ck_common::{
    align_up, ensure_parent_dir, same_file_identity, sanitize_rel_path, CkError, CkResult,
    ProgressSink,
};
use crc32fast::Hasher as Crc32Hasher;
use flate2::read::{MultiGzDecoder, ZlibDecoder};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use lzma_rust2::XzReader;
use md5::{Digest, Md5};
use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

const COPY_BUF_SIZE: usize = 64 * 1024;

// ============================================================================
// Helpers
// ============================================================================

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u32_be(buf: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

fn read_exact_at<R: Read + Seek>(reader: &mut R, offset: u64, buf: &mut [u8]) -> CkResult<()> {
    reader.seek(SeekFrom::Start(offset))?;
    reader.read_exact(buf)?;
    Ok(())
}

fn copy_exact_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut remaining: u64,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    while remaining > 0 {
        sink.check_canceled()?;
        let to_read = remaining.min(buf.len() as u64) as usize;
        let n = reader.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(CkError::invalid_format(
                "stream",
                format!("unexpected EOF with {remaining} bytes remaining"),
            ));
        }
        writer.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    Ok(())
}

fn cstr_from_bytes(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).trim().to_string()
}

fn utf16le_from_bytes(raw: &[u8]) -> String {
    let mut units = Vec::with_capacity(raw.len() / 2);
    for &[b0, b1] in raw.as_chunks::<2>().0 {
        let v = u16::from_le_bytes([b0, b1]);
        if v == 0 {
            break;
        }
        units.push(v);
    }
    String::from_utf16_lossy(&units).trim().to_string()
}

fn sanitize_single_filename(name: &str) -> CkResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err(CkError::InvalidPath(PathBuf::from(name)));
    }
    Ok(trimmed.to_string())
}

// ============================================================================
// 1. Huawei UPDATE.APP
// ============================================================================

const UPDATE_APP_MAGIC: [u8; 4] = [0x55, 0xAA, 0x5A, 0xA5];
const UPDATE_APP_MIN_HEADER: u64 = 98;

#[derive(Debug, Clone)]
struct UpdateAppEntry {
    name: String,
    data_offset: u64,
    file_size: u64,
}

fn parse_update_app_entries(src: &Path) -> CkResult<Vec<UpdateAppEntry>> {
    let mut file = BufReader::with_capacity(COPY_BUF_SIZE, File::open(src)?);
    let file_len = file.seek(SeekFrom::End(0))?;
    file.seek(SeekFrom::Start(0))?;

    let mut entries = Vec::new();
    let mut word = [0u8; 4];

    loop {
        let pos = file.stream_position()?;
        if pos + 4 > file_len {
            break;
        }
        if let Err(e) = file.read_exact(&mut word) {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                break;
            }
            return Err(e.into());
        }
        if word != UPDATE_APP_MAGIC {
            continue;
        }

        // Remaining fixed header after 4-byte magic is 94 bytes (total 98)
        if pos + UPDATE_APP_MIN_HEADER > file_len {
            return Err(CkError::invalid_format(
                "update_app",
                format!("truncated header at offset {pos}"),
            ));
        }

        let mut hdr = [0u8; 94];
        file.read_exact(&mut hdr)?;

        let header_size = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        if header_size < UPDATE_APP_MIN_HEADER {
            return Err(CkError::invalid_format(
                "update_app",
                format!(
                    "invalid header_size {header_size} (< {UPDATE_APP_MIN_HEADER}) at offset {pos}"
                ),
            ));
        }

        // Offsets relative to hdr (which starts at offset +4 from magic):
        // 0..4: header_size
        // 4..20: unknown/hardware_id/file_sequence (16 bytes)
        // 20..24: file_size
        // 24..56: date + time (32 bytes)
        // 56..72: filename (16 bytes)
        // 72..94: null + header_crc + block_size + reserved (22 bytes)
        let file_size = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]) as u64;
        let raw_name = &hdr[56..72];
        let name_slice = raw_name.split(|&b| b == 0).next().unwrap_or(&[]);
        let cleaned: String = name_slice
            .iter()
            .copied()
            .filter(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'\\' | b':'))
            .map(|b| (b as char).to_ascii_lowercase())
            .collect();

        let data_offset = pos
            .checked_add(header_size)
            .ok_or_else(|| CkError::invalid_format("update_app", "header offset overflow"))?;
        let data_end = data_offset
            .checked_add(file_size)
            .ok_or_else(|| CkError::invalid_format("update_app", "data size overflow"))?;
        if data_end > file_len {
            return Err(CkError::invalid_format(
                "update_app",
                format!(
                    "entry '{cleaned}' payload ({data_offset}..{data_end}) exceeds file length ({file_len})"
                ),
            ));
        }

        let name = if cleaned.is_empty() {
            format!("unnamed_{}", entries.len())
        } else {
            cleaned
        };

        entries.push(UpdateAppEntry {
            name,
            data_offset,
            file_size,
        });

        let next_pos = align_up(data_end, 4);
        if next_pos > file_len {
            break;
        }
        file.seek(SeekFrom::Start(next_pos))?;
    }

    if entries.is_empty() {
        return Err(CkError::invalid_format(
            "update_app",
            "no valid UPDATE.APP partition headers (magic 0x55AA5AA5) found",
        ));
    }

    Ok(entries)
}

/// Lists all embedded partitions in a Huawei `UPDATE.APP` archive as `(name, size_bytes)`.
pub fn list_update_app(src: &Path) -> CkResult<Vec<(String, u64)>> {
    let entries = parse_update_app_entries(src)?;
    Ok(entries.into_iter().map(|e| (e.name, e.file_size)).collect())
}

/// Extracts partitions from a Huawei `UPDATE.APP` archive to `out_dir`.
pub fn extract_update_app(
    src: &Path,
    out_dir: &Path,
    filter: Option<&[String]>,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let entries = parse_update_app_entries(src)?;
    fs::create_dir_all(out_dir)?;

    let mut file = BufReader::with_capacity(COPY_BUF_SIZE, File::open(src)?);
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    let mut extracted = Vec::new();
    let total = entries.len();

    for (idx, entry) in entries.iter().enumerate() {
        sink.check_canceled()?;
        if let Some(flist) = filter {
            if !flist.is_empty() {
                let matched = flist.iter().any(|f| {
                    let norm = f.trim().trim_end_matches(".img");
                    norm.eq_ignore_ascii_case(&entry.name)
                });
                if !matched {
                    continue;
                }
            }
        }

        let count = name_counts.entry(entry.name.clone()).or_insert(0);
        *count += 1;
        let out_stem = if *count == 1 {
            entry.name.clone()
        } else {
            format!("{}_{}", entry.name, *count)
        };
        let rel = format!("{out_stem}.img");
        let dest = sanitize_rel_path(out_dir, &rel)?;
        ensure_parent_dir(&dest)?;

        sink.progress(
            Some((idx as f32 / total.max(1) as f32) * 100.0),
            &format!("Extracting {rel} ({} bytes)", entry.file_size),
        );

        file.seek(SeekFrom::Start(entry.data_offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(&mut file, &mut out, entry.file_size, sink)?;
        out.flush()?;
        extracted.push(dest);
    }

    sink.progress(Some(100.0), "UPDATE.APP extraction complete");
    Ok(extracted)
}

// ============================================================================
// 2. Unisoc / Spreadtrum .pac
// ============================================================================

const PAC_HEADER_SIZE: u64 = 2124;
const PAC_MAGIC_OFFSET: usize = 2116;
const PAC_MAGIC: u32 = 0xFFFA_FFFA;
const PAC_FILE_STRUCT_SIZE: u32 = 2580;

fn pac_payload_range(entry: &[u8]) -> (u64, u64) {
    let size = (u64::from(read_u32_le(entry, 1532)) << 32) | u64::from(read_u32_le(entry, 1540));
    let offset = (u64::from(read_u32_le(entry, 1536)) << 32) | u64::from(read_u32_le(entry, 1552));
    (offset, size)
}

/// Extracts a Unisoc / Spreadtrum `.pac` firmware package to `out_dir`.
pub fn extract_pac(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < PAC_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "pac",
            format!("file too small ({file_len} bytes < {PAC_HEADER_SIZE})"),
        ));
    }

    let mut head = vec![0u8; PAC_HEADER_SIZE as usize];
    read_exact_at(&mut file, 0, &mut head)?;

    let magic = u32::from_le_bytes([
        head[PAC_MAGIC_OFFSET],
        head[PAC_MAGIC_OFFSET + 1],
        head[PAC_MAGIC_OFFSET + 2],
        head[PAC_MAGIC_OFFSET + 3],
    ]);
    if magic != PAC_MAGIC {
        return Err(CkError::invalid_format(
            "pac",
            format!("bad pac_magic: expected 0x{PAC_MAGIC:08X}, got 0x{magic:08X}"),
        ));
    }

    let file_count = u32::from_le_bytes([head[1076], head[1077], head[1078], head[1079]]);
    let dir_offset = u32::from_le_bytes([head[1080], head[1081], head[1082], head[1083]]) as u64;

    if file_count > 1024 {
        return Err(CkError::invalid_format(
            "pac",
            format!("unreasonable file_count: {file_count}"),
        ));
    }
    if dir_offset < PAC_HEADER_SIZE || dir_offset >= file_len {
        return Err(CkError::invalid_format(
            "pac",
            format!("invalid dir_offset: {dir_offset}"),
        ));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();
    let mut entry_offset = dir_offset;

    for idx in 0..file_count {
        sink.check_canceled()?;
        if entry_offset + PAC_FILE_STRUCT_SIZE as u64 > file_len {
            return Err(CkError::invalid_format(
                "pac",
                format!("truncated file directory entry {idx}"),
            ));
        }

        let mut entry = vec![0u8; PAC_FILE_STRUCT_SIZE as usize];
        read_exact_at(&mut file, entry_offset, &mut entry)?;

        let struct_size = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
        if struct_size < PAC_FILE_STRUCT_SIZE {
            return Err(CkError::invalid_format(
                "pac",
                format!("unexpected PAC entry struct_size {struct_size} at index {idx}"),
            ));
        }
        entry_offset = entry_offset
            .checked_add(struct_size as u64)
            .filter(|&end| end <= file_len)
            .ok_or_else(|| CkError::invalid_format("pac", "entry exceeds directory bounds"))?;

        let name = utf16le_from_bytes(&entry[516..1028]);
        let (pac_offset, size) = pac_payload_range(&entry);
        if name.is_empty() || pac_offset == 0 || size == 0 {
            continue;
        }

        let safe_name = sanitize_single_filename(&name)?;
        let data_end = pac_offset
            .checked_add(size)
            .ok_or_else(|| CkError::invalid_format("pac", "payload offset overflow"))?;
        if data_end > file_len {
            return Err(CkError::invalid_format(
                "pac",
                format!("entry '{safe_name}' exceeds file bounds ({data_end} > {file_len})"),
            ));
        }

        let dest = sanitize_rel_path(out_dir, &safe_name)?;
        ensure_parent_dir(&dest)?;
        sink.progress(
            Some((idx as f32 / file_count.max(1) as f32) * 100.0),
            &format!("Extracting PAC entry {safe_name}"),
        );

        file.seek(SeekFrom::Start(pac_offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(&mut file, &mut out, size, sink)?;
        out.flush()?;
        extracted.push(dest);
    }

    sink.progress(Some(100.0), "PAC extraction complete");
    Ok(extracted)
}

// ============================================================================
// 3. LG KDZ & DZ
// ============================================================================

use ck_common::detect::KDZ_MAGICS;
const KDZ_ENTRY_SIZE: u64 = 272;

/// Extracts embedded files (typically `.dz` / `.dll` / `.dylib`) from an LG `.kdz` container.
pub fn extract_kdz(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < 8 + KDZ_ENTRY_SIZE {
        return Err(CkError::invalid_format(
            "kdz",
            format!("file too small ({file_len} bytes)"),
        ));
    }

    file.seek(SeekFrom::Start(0))?;
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)?;
    if !KDZ_MAGICS.iter().any(|m| m == &magic) {
        return Err(CkError::invalid_format(
            "kdz",
            format!("unrecognized KDZ header magic: {:02X?}", magic),
        ));
    }

    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    let mut last = false;
    let mut cont = true;
    let mut data_start = u64::MAX;

    while cont {
        let pos = file.stream_position()?;
        if pos + KDZ_ENTRY_SIZE > file_len || pos >= data_start {
            break;
        }
        let mut buf = [0u8; KDZ_ENTRY_SIZE as usize];
        file.read_exact(&mut buf)?;

        let name = cstr_from_bytes(&buf[0..256]);
        let length = read_u64_le(&buf, 256);
        let offset = read_u64_le(&buf, 264);

        if name.is_empty() && length == 0 && offset == 0 {
            break;
        }

        let end = offset
            .checked_add(length)
            .ok_or_else(|| CkError::invalid_format("kdz", "entry offset overflow"))?;
        if end > file_len {
            return Err(CkError::invalid_format(
                "kdz",
                format!("entry '{name}' exceeds file bounds ({end} > {file_len})"),
            ));
        }

        if offset < data_start {
            data_start = offset;
        }
        entries.push((name, offset, length));

        cont = !last;
        let mut marker = [0u8; 1];
        if file.read(&mut marker)? == 0 {
            break;
        }
        match marker[0] {
            0x03 => last = true,
            0x00 => cont = false,
            _ => {
                file.seek(SeekFrom::Current(-1))?;
            }
        }
    }

    if entries.is_empty() {
        return Err(CkError::invalid_format("kdz", "no entries found in KDZ"));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();
    let total = entries.len();

    for (idx, (name, offset, length)) in entries.into_iter().enumerate() {
        sink.check_canceled()?;
        let safe_name = if name.is_empty() {
            format!("kdz_entry_{idx}.bin")
        } else {
            sanitize_single_filename(&name)?
        };
        let dest = sanitize_rel_path(out_dir, &safe_name)?;
        ensure_parent_dir(&dest)?;
        sink.progress(
            Some((idx as f32 / total.max(1) as f32) * 100.0),
            &format!("Extracting KDZ entry {safe_name}"),
        );

        file.seek(SeekFrom::Start(offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(&mut file, &mut out, length, sink)?;
        out.flush()?;
        extracted.push(dest);
    }

    sink.progress(Some(100.0), "KDZ extraction complete");
    Ok(extracted)
}

const DZ_FILE_MAGIC: [u8; 4] = [0x32, 0x96, 0x18, 0x74];
const DZ_CHUNK_MAGIC: [u8; 4] = [0x30, 0x12, 0x95, 0x78];
const DZ_HEADER_LEN: u64 = 512;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Extracts zlib or zstd compressed chunks from an LG `.dz` firmware archive.
pub fn extract_dz(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < DZ_HEADER_LEN {
        return Err(CkError::invalid_format(
            "dz",
            format!("file too small ({file_len} bytes < {DZ_HEADER_LEN})"),
        ));
    }

    let mut magic = [0u8; 4];
    read_exact_at(&mut file, 0, &mut magic)?;
    if magic != DZ_FILE_MAGIC {
        return Err(CkError::invalid_format(
            "dz",
            format!("invalid DZ file magic: {:02X?}", magic),
        ));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();
    let mut pos = DZ_HEADER_LEN;
    let mut idx = 0usize;

    while pos + DZ_HEADER_LEN <= file_len {
        sink.check_canceled()?;
        let mut hdr = [0u8; DZ_HEADER_LEN as usize];
        read_exact_at(&mut file, pos, &mut hdr)?;

        if hdr[0..4] != DZ_CHUNK_MAGIC {
            return Err(CkError::invalid_format(
                "dz",
                format!("bad DZ chunk magic at offset {pos}: {:02X?}", &hdr[0..4]),
            ));
        }

        let slice_name = cstr_from_bytes(&hdr[4..36]);
        let chunk_name = cstr_from_bytes(&hdr[36..100]);
        let data_size = u32::from_le_bytes([hdr[104], hdr[105], hdr[106], hdr[107]]) as u64;
        let data_offset = pos + DZ_HEADER_LEN;
        let data_end = data_offset
            .checked_add(data_size)
            .ok_or_else(|| CkError::invalid_format("dz", "chunk size overflow"))?;
        if data_end > file_len {
            return Err(CkError::invalid_format(
                "dz",
                format!("chunk {idx} payload exceeds file bounds ({data_end} > {file_len})"),
            ));
        }

        let raw_out_name = if !chunk_name.is_empty() {
            chunk_name
        } else if !slice_name.is_empty() {
            format!("{slice_name}_{idx}.bin")
        } else {
            format!("chunk_{idx}.bin")
        };
        let safe_name = sanitize_single_filename(&raw_out_name)?;
        let dest = sanitize_rel_path(out_dir, &safe_name)?;
        ensure_parent_dir(&dest)?;

        sink.progress(
            Some((pos as f32 / file_len.max(1) as f32) * 100.0),
            &format!("Decompressing DZ chunk {safe_name}"),
        );

        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        if data_size > 0 {
            let mut peek = [0u8; 4];
            let peek_len = (data_size as usize).min(4);
            read_exact_at(&mut file, data_offset, &mut peek[..peek_len])?;
            file.seek(SeekFrom::Start(data_offset))?;

            let limited = (&mut file).take(data_size);
            if peek_len == 4 && peek == ZSTD_MAGIC {
                let mut dec = zstd::stream::Decoder::new(limited)?;
                stream_copy_cancel(&mut dec, &mut out, sink)?;
            } else {
                let mut dec = ZlibDecoder::new(limited);
                stream_copy_cancel(&mut dec, &mut out, sink)?;
            }
        }
        out.flush()?;
        extracted.push(dest);

        pos = data_end;
        idx += 1;
    }

    sink.progress(Some(100.0), "DZ extraction complete");
    Ok(extracted)
}

fn stream_copy_cancel<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut total = 0u64;
    loop {
        sink.check_canceled()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        total += n as u64;
    }
    Ok(total)
}

// ============================================================================
// 4. Nokia NB0
// ============================================================================

const NB0_ENTRY_SIZE: u64 = 64;

/// Extracts a Nokia `.nb0` firmware package to `out_dir`.
pub fn extract_nb0(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < 4 {
        return Err(CkError::invalid_format("nb0", "file too small (< 4 bytes)"));
    }

    file.seek(SeekFrom::Start(0))?;
    let count = file.read_u32::<LittleEndian>()? as u64;
    let data_base = count
        .checked_mul(NB0_ENTRY_SIZE)
        .and_then(|v| v.checked_add(4))
        .ok_or_else(|| CkError::invalid_format("nb0", "file count overflow"))?;
    if count == 0 || data_base > file_len {
        return Err(CkError::invalid_format(
            "nb0",
            format!("invalid NB0 entry count {count} for file length {file_len}"),
        ));
    }

    let mut entries = Vec::with_capacity(count as usize);
    let mut last_offset = 0u64;
    for idx in 0..count {
        let mut buf = [0u8; NB0_ENTRY_SIZE as usize];
        file.read_exact(&mut buf)?;
        let offset = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as u64;
        let size = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as u64;
        if offset < last_offset {
            return Err(CkError::invalid_format(
                "nb0",
                format!("non-monotonic entry offset at index {idx}"),
            ));
        }
        last_offset = offset;
        let name = cstr_from_bytes(&buf[16..64]);
        entries.push((name, offset, size));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();
    let total = entries.len();

    for (idx, (name, rel_offset, size)) in entries.into_iter().enumerate() {
        sink.check_canceled()?;
        let abs_offset = data_base
            .checked_add(rel_offset)
            .ok_or_else(|| CkError::invalid_format("nb0", "data offset overflow"))?;
        let data_end = abs_offset
            .checked_add(size)
            .ok_or_else(|| CkError::invalid_format("nb0", "data size overflow"))?;
        if data_end > file_len {
            return Err(CkError::invalid_format(
                "nb0",
                format!("NB0 entry '{name}' exceeds file bounds ({data_end} > {file_len})"),
            ));
        }

        let safe_name = if name.is_empty() {
            format!("nb0_part_{idx}.bin")
        } else {
            sanitize_single_filename(&name)?
        };
        let dest = sanitize_rel_path(out_dir, &safe_name)?;
        ensure_parent_dir(&dest)?;

        sink.progress(
            Some((idx as f32 / total.max(1) as f32) * 100.0),
            &format!("Extracting NB0 entry {safe_name}"),
        );

        file.seek(SeekFrom::Start(abs_offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(&mut file, &mut out, size, sink)?;
        out.flush()?;
        extracted.push(dest);
    }

    sink.progress(Some(100.0), "NB0 extraction complete");
    Ok(extracted)
}

// ============================================================================
// 5. Allwinner IMAGEWTY
// ============================================================================

const IMAGEWTY_MAGIC: &[u8; 8] = b"IMAGEWTY";
const IMAGEWTY_FILEHDR_LEN: u64 = 1024;

/// Extracts an unencrypted Allwinner `IMAGEWTY` (v1/v3) firmware image to `out_dir`.
pub fn extract_allwinner(
    src: &Path,
    out_dir: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < IMAGEWTY_FILEHDR_LEN {
        return Err(CkError::invalid_format(
            "allwinner",
            format!("file too small ({file_len} bytes < {IMAGEWTY_FILEHDR_LEN})"),
        ));
    }

    let mut hdr = [0u8; 64];
    read_exact_at(&mut file, 0, &mut hdr)?;
    if &hdr[0..8] != IMAGEWTY_MAGIC {
        return Err(CkError::invalid_format(
            "allwinner",
            "missing IMAGEWTY magic (file may be encrypted or not an Allwinner image)",
        ));
    }

    let header_version = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    let image_header_size = u32::from_le_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]) as u64;
    let is_v3 = header_version >= 0x0300;
    let num_files = if is_v3 {
        u32::from_le_bytes([hdr[60], hdr[61], hdr[62], hdr[63]]) as u64
    } else {
        u32::from_le_bytes([hdr[56], hdr[57], hdr[58], hdr[59]]) as u64
    };

    let table_offset = if image_header_size >= IMAGEWTY_FILEHDR_LEN {
        image_header_size
    } else {
        IMAGEWTY_FILEHDR_LEN
    };
    let table_end = num_files
        .checked_mul(IMAGEWTY_FILEHDR_LEN)
        .and_then(|v| v.checked_add(table_offset))
        .ok_or_else(|| CkError::invalid_format("allwinner", "file table overflow"))?;
    if num_files == 0 || table_end > file_len {
        return Err(CkError::invalid_format(
            "allwinner",
            format!("invalid num_files ({num_files}) or table bounds ({table_end} > {file_len})"),
        ));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();

    for idx in 0..num_files {
        sink.check_canceled()?;
        let mut fhdr = [0u8; IMAGEWTY_FILEHDR_LEN as usize];
        read_exact_at(
            &mut file,
            table_offset + idx * IMAGEWTY_FILEHDR_LEN,
            &mut fhdr,
        )?;

        let maintype = cstr_from_bytes(&fhdr[8..16]);
        let subtype = cstr_from_bytes(&fhdr[16..32]);

        let (raw_name, stored_len, orig_len, offset) = if is_v3 {
            let name = cstr_from_bytes(&fhdr[0x24..0x124]);
            let stored = read_u32_le(&fhdr, 0x124) as u64;
            let orig = read_u32_le(&fhdr, 0x12C) as u64;
            let off = read_u32_le(&fhdr, 0x134) as u64;
            (name, stored, orig, off)
        } else {
            let stored = read_u32_le(&fhdr, 0x24) as u64;
            let orig = read_u32_le(&fhdr, 0x28) as u64;
            let off = read_u32_le(&fhdr, 0x2C) as u64;
            let name = cstr_from_bytes(&fhdr[0x34..0x134]);
            (name, stored, orig, off)
        };

        let size = if orig_len > 0 && (stored_len == 0 || orig_len <= stored_len) {
            orig_len
        } else {
            stored_len
        };
        let end = offset
            .checked_add(size)
            .ok_or_else(|| CkError::invalid_format("allwinner", "entry offset overflow"))?;
        if end > file_len {
            return Err(CkError::invalid_format(
                "allwinner",
                format!("entry {idx} exceeds file bounds ({end} > {file_len})"),
            ));
        }

        let trimmed_name = raw_name.trim_start_matches(['/', '\\']);
        let rel = if !trimmed_name.is_empty() {
            trimmed_name.to_string()
        } else if !maintype.is_empty() || !subtype.is_empty() {
            format!("{maintype}_{subtype}.bin")
        } else {
            format!("item_{idx}.bin")
        };

        let dest = sanitize_rel_path(out_dir, &rel)?;
        ensure_parent_dir(&dest)?;
        sink.progress(
            Some((idx as f32 / num_files.max(1) as f32) * 100.0),
            &format!("Extracting IMAGEWTY entry {rel}"),
        );

        file.seek(SeekFrom::Start(offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(&mut file, &mut out, size, sink)?;
        out.flush()?;
        extracted.push(dest);
    }

    sink.progress(Some(100.0), "Allwinner IMAGEWTY extraction complete");
    Ok(extracted)
}

// ============================================================================
// 6. Amlogic Burn Image
// ============================================================================

const AMLOGIC_MAGIC: u32 = 0x27B5_1956;
const AML_HEADER_SIZE: u64 = 72;
const AML_V2_ITEM_SIZE: u64 = 576;

/// Extracts an Amlogic v2 burn image to `out_dir` and generates `config/image.cfg`.
pub fn extract_amlogic(
    src: &Path,
    out_dir: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < AML_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "amlogic",
            format!("file too small ({file_len} bytes < {AML_HEADER_SIZE})"),
        ));
    }

    let mut hdr = [0u8; AML_HEADER_SIZE as usize];
    read_exact_at(&mut file, 0, &mut hdr)?;

    let version = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let magic = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    let item_num = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]) as u64;

    if magic != AMLOGIC_MAGIC {
        return Err(CkError::invalid_format(
            "amlogic",
            format!("invalid Amlogic magic: expected 0x{AMLOGIC_MAGIC:08X}, got 0x{magic:08X}"),
        ));
    }
    if version != 2 {
        return Err(CkError::Unsupported(format!(
            "only Amlogic burn image v2 is supported (got v{version})"
        )));
    }

    let table_end = item_num
        .checked_mul(AML_V2_ITEM_SIZE)
        .and_then(|v| v.checked_add(AML_HEADER_SIZE))
        .ok_or_else(|| CkError::invalid_format("amlogic", "item table overflow"))?;
    if table_end > file_len {
        return Err(CkError::invalid_format(
            "amlogic",
            format!("item table exceeds file bounds ({table_end} > {file_len})"),
        ));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();
    let mut partitions: Vec<(String, String)> = Vec::new();
    let mut verify_set: HashSet<String> = HashSet::new();

    for idx in 0..item_num {
        sink.check_canceled()?;
        let mut item = [0u8; AML_V2_ITEM_SIZE as usize];
        read_exact_at(
            &mut file,
            AML_HEADER_SIZE + idx * AML_V2_ITEM_SIZE,
            &mut item,
        )?;

        let data_offset = read_u64_le(&item, 8);
        let data_size = read_u64_le(&item, 16);
        let main_type = cstr_from_bytes(&item[24..280]);
        let sub_type = cstr_from_bytes(&item[280..536]);

        if main_type == "VERIFY" {
            verify_set.insert(sub_type);
            continue;
        }

        let end = data_offset
            .checked_add(data_size)
            .ok_or_else(|| CkError::invalid_format("amlogic", "item size overflow"))?;
        if end > file_len {
            return Err(CkError::invalid_format(
                "amlogic",
                format!("item '{sub_type}.{main_type}' exceeds file bounds ({end} > {file_len})"),
            ));
        }

        let fname = sanitize_single_filename(&format!("{sub_type}.{main_type}"))?;
        let dest = sanitize_rel_path(out_dir, &fname)?;
        ensure_parent_dir(&dest)?;

        sink.progress(
            Some((idx as f32 / item_num.max(1) as f32) * 100.0),
            &format!("Extracting Amlogic item {fname}"),
        );

        file.seek(SeekFrom::Start(data_offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(&mut file, &mut out, data_size, sink)?;
        out.flush()?;

        partitions.push((main_type, sub_type));
        extracted.push(dest);
    }

    // Write config/image.cfg
    let cfg_path = sanitize_rel_path(out_dir, "config/image.cfg")?;
    ensure_parent_dir(&cfg_path)?;
    let mut cfg = String::from("[LIST_NORMAL]\n");
    for (main_t, sub_t) in &partitions {
        if !verify_set.contains(sub_t) {
            cfg.push_str(&format!(
                "file=\"{sub_t}.{main_t}\"\t\tmain_type=\"{main_t}\"\t\tsub_type=\"{sub_t}\"\n"
            ));
        }
    }
    cfg.push_str("[LIST_VERIFY]\n");
    for (main_t, sub_t) in &partitions {
        if verify_set.contains(sub_t) {
            cfg.push_str(&format!(
                "file=\"{sub_t}.{main_t}\"\t\tmain_type=\"{main_t}\"\t\tsub_type=\"{sub_t}\"\n"
            ));
        }
    }
    fs::write(&cfg_path, cfg)?;

    sink.progress(Some(100.0), "Amlogic extraction complete");
    Ok(extracted)
}

// ============================================================================
// 7. Linux RomFS (-rom1fs-)
// ============================================================================

const ROMFS_MAGIC: &[u8; 8] = b"-rom1fs-";

fn read_romfs_cstr_padded(file: &mut File, start: u64, file_len: u64) -> CkResult<(String, u64)> {
    file.seek(SeekFrom::Start(start))?;
    let mut raw = Vec::new();
    let mut chunk = [0u8; 16];
    let mut cur = start;

    loop {
        if file_len.checked_sub(cur).is_none_or(|n| n < 16) {
            return Err(CkError::invalid_format(
                "romfs",
                format!("truncated padded string at offset {start}"),
            ));
        }
        file.read_exact(&mut chunk)?;
        if let Some(nul) = chunk.iter().position(|&b| b == 0) {
            raw.extend_from_slice(&chunk[..nul]);
            let end = align_up(start + raw.len() as u64 + 1, 16);
            return Ok((String::from_utf8_lossy(&raw).into_owned(), end));
        }
        raw.extend_from_slice(&chunk);
        cur += 16;
        if raw.len() > 4096 {
            return Err(CkError::invalid_format(
                "romfs",
                format!("string exceeds 4096 bytes at offset {start}"),
            ));
        }
    }
}

/// Extracts a Linux `romfs` (`-rom1fs-`) filesystem image into `out_dir`.
/// Returns the number of extracted regular files.
pub fn extract_romfs(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<usize> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < 32 {
        return Err(CkError::invalid_format(
            "romfs",
            format!("file too small ({file_len} bytes)"),
        ));
    }

    let mut hdr = [0u8; 16];
    read_exact_at(&mut file, 0, &mut hdr)?;
    if &hdr[0..8] != ROMFS_MAGIC {
        return Err(CkError::invalid_format("romfs", "invalid -rom1fs- magic"));
    }

    let full_size = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    if full_size.checked_sub(16).is_none() || file_len.checked_sub(full_size).is_none() {
        return Err(CkError::invalid_format(
            "romfs",
            format!("invalid declared size {full_size} for {file_len} bytes"),
        ));
    }
    let bound = full_size;

    let (_vol_name, first_entry) = read_romfs_cstr_padded(&mut file, 16, bound)?;
    fs::create_dir_all(out_dir)?;

    let mut visited = HashSet::new();
    let mut extracted_files = 0usize;

    // Determine initial directory entry offset (handle both `.` root entry and direct entries)
    let mut queue: Vec<(u64, String)> = Vec::new();
    if bound.checked_sub(first_entry).is_none_or(|n| n < 16) {
        return Err(CkError::invalid_format("romfs", "truncated root inode"));
    }
    {
        let mut first_hdr = [0u8; 16];
        read_exact_at(&mut file, first_entry, &mut first_hdr)?;
        let next_mode = read_u32_be(&first_hdr, 0);
        let spec_info = read_u32_be(&first_hdr, 4) as u64;
        let (first_name, _) = read_romfs_cstr_padded(&mut file, first_entry + 16, bound)?;
        let ftype = next_mode & 0x07;
        if ftype == 1 && first_name == "." && spec_info != 0 && spec_info != first_entry {
            queue.push((spec_info, String::new()));
        } else {
            queue.push((first_entry, String::new()));
        }
    }

    while let Some((mut entry_off, dir_prefix)) = queue.pop() {
        while entry_off != 0 {
            sink.check_canceled()?;
            if !visited.insert(entry_off) {
                break;
            }
            if bound.checked_sub(entry_off).is_none_or(|n| n < 16) {
                return Err(CkError::invalid_format(
                    "romfs",
                    format!("entry header at offset {entry_off} exceeds image size {bound}"),
                ));
            }

            let mut ehdr = [0u8; 16];
            read_exact_at(&mut file, entry_off, &mut ehdr)?;
            let next_mode = read_u32_be(&ehdr, 0);
            let spec_info = read_u32_be(&ehdr, 4) as u64;
            let size = read_u32_be(&ehdr, 8) as u64;

            let ftype = next_mode & 0x07;
            let next_off = (next_mode & !0x0F) as u64;

            let (name, data_off) = read_romfs_cstr_padded(&mut file, entry_off + 16, bound)?;
            if name != "." && name != ".." && !name.is_empty() {
                let safe_segment = sanitize_single_filename(&name)?;
                let rel = if dir_prefix.is_empty() {
                    safe_segment
                } else {
                    format!("{dir_prefix}/{safe_segment}")
                };

                match ftype {
                    1 => {
                        // Directory
                        let dest = sanitize_rel_path(out_dir, &rel)?;
                        fs::create_dir_all(&dest)?;
                        if spec_info != 0 && !visited.contains(&spec_info) {
                            queue.push((spec_info, rel));
                        }
                    }
                    2 => {
                        // Regular file
                        if bound
                            .checked_sub(data_off)
                            .is_none_or(|available| size > available)
                        {
                            return Err(CkError::invalid_format(
                                "romfs",
                                format!("file '{rel}' data exceeds image size {bound}"),
                            ));
                        }
                        let dest = sanitize_rel_path(out_dir, &rel)?;
                        ensure_parent_dir(&dest)?;
                        file.seek(SeekFrom::Start(data_off))?;
                        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
                        copy_exact_stream(&mut file, &mut out, size, sink)?;
                        out.flush()?;
                        extracted_files += 1;
                    }
                    _ => {
                        // Hardlink/symlink/device/fifo/socket skipped cleanly on cross-platform extract
                    }
                }
            }

            entry_off = next_off;
        }
    }

    sink.progress(Some(100.0), "RomFS extraction complete");
    Ok(extracted_files)
}

// ============================================================================
// 8. Rockchip RSCE (resource.img)
// ============================================================================

const RSCE_HEADER_MAGIC: &[u8; 4] = b"RSCE";
const RSCE_ENTRY_MAGIC: &[u8; 4] = b"ENTR";
const RSCE_BLOCK_SIZE: u64 = 512;

/// Unpacks a Rockchip `RSCE` resource image into `out_dir`, returning the extracted entry names in order.
pub fn unpack_rsce(src: &Path, out_dir: &Path) -> CkResult<Vec<String>> {
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < RSCE_BLOCK_SIZE {
        return Err(CkError::invalid_format(
            "rsce",
            format!("file too small ({file_len} bytes < {RSCE_BLOCK_SIZE})"),
        ));
    }

    let mut hdr = [0u8; RSCE_BLOCK_SIZE as usize];
    read_exact_at(&mut file, 0, &mut hdr)?;
    if &hdr[0..4] != RSCE_HEADER_MAGIC {
        return Err(CkError::invalid_format("rsce", "invalid RSCE header magic"));
    }

    let tbl_blk_off = (hdr[9] as u64).max(1);
    let tbl_rec_blks = (hdr[10] as u64).max(1);
    let file_count = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as u64;

    let tbl_start = tbl_blk_off * RSCE_BLOCK_SIZE;
    let rec_size = tbl_rec_blks * RSCE_BLOCK_SIZE;
    let tbl_end = file_count
        .checked_mul(rec_size)
        .and_then(|v| v.checked_add(tbl_start))
        .ok_or_else(|| CkError::invalid_format("rsce", "entry table overflow"))?;
    if tbl_end > file_len {
        return Err(CkError::invalid_format(
            "rsce",
            format!("RSCE table exceeds file bounds ({tbl_end} > {file_len})"),
        ));
    }

    fs::create_dir_all(out_dir)?;
    let mut names = Vec::with_capacity(file_count as usize);

    for idx in 0..file_count {
        let mut entry = [0u8; RSCE_BLOCK_SIZE as usize];
        read_exact_at(&mut file, tbl_start + idx * rec_size, &mut entry)?;
        if &entry[0..4] != RSCE_ENTRY_MAGIC {
            return Err(CkError::invalid_format(
                "rsce",
                format!("invalid ENTR magic at entry {idx}"),
            ));
        }

        let name = cstr_from_bytes(&entry[4..260]);
        if name.is_empty() {
            return Err(CkError::invalid_format(
                "rsce",
                format!("empty filename at entry {idx}"),
            ));
        }
        let blk_offset =
            u32::from_le_bytes([entry[260], entry[261], entry[262], entry[263]]) as u64;
        let size = u32::from_le_bytes([entry[264], entry[265], entry[266], entry[267]]) as u64;
        let byte_offset = blk_offset
            .checked_mul(RSCE_BLOCK_SIZE)
            .ok_or_else(|| CkError::invalid_format("rsce", "entry block offset overflow"))?;
        let end = byte_offset
            .checked_add(size)
            .ok_or_else(|| CkError::invalid_format("rsce", "entry size overflow"))?;
        if end > file_len {
            return Err(CkError::invalid_format(
                "rsce",
                format!("entry '{name}' exceeds file bounds ({end} > {file_len})"),
            ));
        }

        let dest = sanitize_rel_path(out_dir, &name)?;
        ensure_parent_dir(&dest)?;
        let mut data = vec![0u8; size as usize];
        read_exact_at(&mut file, byte_offset, &mut data)?;
        fs::write(&dest, &data)?;
        names.push(name);
    }

    Ok(names)
}

/// Repacks files from `src_dir` into a Rockchip `RSCE` resource image, preserving the file ordering in `order_file`.
pub fn repack_rsce(src_dir: &Path, order_file: &Path, out_img: &Path) -> CkResult<()> {
    if !src_dir.is_dir() {
        return Err(CkError::NotFound(format!(
            "RSCE source directory not found: {}",
            src_dir.display()
        )));
    }

    let mut ordered_files: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if order_file.is_file() {
        let content = fs::read_to_string(order_file)?;
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = sanitize_rel_path(src_dir, trimmed)?;
            if p.is_file() && seen.insert(trimmed.to_string()) {
                ordered_files.push(trimmed.to_string());
            }
        }
    }

    // Collect any remaining files in src_dir deterministically
    let mut extra: Vec<String> = Vec::new();
    for entry in WalkDir::new(src_dir).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(src_dir)
            .map_err(|e| CkError::Other(e.to_string()))?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !seen.contains(&rel_str) {
            extra.push(rel_str);
        }
    }
    extra.sort();
    for item in extra {
        if seen.insert(item.clone()) {
            ordered_files.push(item);
        }
    }

    ensure_parent_dir(out_img)?;
    let file_count = ordered_files.len() as u32;

    let mut hdr = [0u8; RSCE_BLOCK_SIZE as usize];
    hdr[0..4].copy_from_slice(RSCE_HEADER_MAGIC);
    hdr[8] = 1; // HdrBlkSize
    hdr[9] = 1; // FileTblBlkOffset
    hdr[10] = 1; // FileTblRecBlkSize
    hdr[11] = 0; // Unknown
    hdr[12..16].copy_from_slice(&file_count.to_le_bytes());

    let mut cur_blk_offset: u64 = 1 + ordered_files.len() as u64;
    let mut entry_records: Vec<[u8; RSCE_BLOCK_SIZE as usize]> =
        Vec::with_capacity(ordered_files.len());
    let mut payloads: Vec<Vec<u8>> = Vec::with_capacity(ordered_files.len());

    for rel in &ordered_files {
        let name_bytes = rel.as_bytes();
        if name_bytes.len() >= 256 {
            return Err(CkError::InvalidArgument(format!(
                "RSCE filename too long (>= 256 bytes): {rel}"
            )));
        }
        let p = sanitize_rel_path(src_dir, rel)?;
        let data = fs::read(&p)?;
        let data_len = u32::try_from(data.len()).map_err(|_| {
            CkError::InvalidArgument(format!("RSCE entry exceeds u32 max size: {rel}"))
        })?;
        let blk_off_u32 = u32::try_from(cur_blk_offset).map_err(|_| {
            CkError::InvalidArgument("RSCE image exceeds u32 block offset limit".to_string())
        })?;

        let mut rec = [0u8; RSCE_BLOCK_SIZE as usize];
        rec[0..4].copy_from_slice(RSCE_ENTRY_MAGIC);
        rec[4..4 + name_bytes.len()].copy_from_slice(name_bytes);
        rec[260..264].copy_from_slice(&blk_off_u32.to_le_bytes());
        rec[264..268].copy_from_slice(&data_len.to_le_bytes());

        let padded_len = align_up(data.len() as u64, RSCE_BLOCK_SIZE);
        cur_blk_offset += padded_len / RSCE_BLOCK_SIZE;

        entry_records.push(rec);
        payloads.push(data);
    }

    let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(out_img)?);
    out.write_all(&hdr)?;
    for rec in &entry_records {
        out.write_all(rec)?;
    }
    let zeros = [0u8; RSCE_BLOCK_SIZE as usize];
    for data in &payloads {
        out.write_all(data)?;
        let rem = data.len() % RSCE_BLOCK_SIZE as usize;
        if rem != 0 {
            out.write_all(&zeros[..RSCE_BLOCK_SIZE as usize - rem])?;
        }
    }
    out.flush()?;
    Ok(())
}

// ============================================================================
// 9. MIO Plugin Package (MPK) — supports binary !MPK and legacy ZIP .mpk
// ============================================================================

const MPK_MAGIC: &[u8; 4] = b"!MPK";
const MPK_ENTRY_MAGIC: &[u8; 2] = b"!F";
const MPK_HEADER_SIZE: u64 = 2048;
const MPK_ENTRY_SIZE: u64 = 512;
const MPK_COMPRESS_NONE: u32 = 0;
const MPK_COMPRESS_ZLIB: u32 = 1;
const MPK_COMPRESS_ZSTD: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MpkEntryInfo {
    pub path: String,
    pub compress: u32,
    pub offset: u64,
    pub size: u64,
    #[serde(default)]
    pub compressed_size: Option<u64>,
}

fn is_zip_magic(magic: &[u8; 4]) -> bool {
    magic == b"PK\x03\x04" || magic == b"PK\x05\x06" || magic == b"PK\x07\x08"
}

fn verify_mpk_crc(file: &mut File, expected_crc: u32) -> CkResult<()> {
    if expected_crc == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(MPK_HEADER_SIZE))?;
    let mut hasher = Crc32Hasher::new();
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hasher.finalize();
    if actual != expected_crc {
        return Err(CkError::Integrity(format!(
            "MPK CRC32 mismatch: expected 0x{expected_crc:08X}, got 0x{actual:08X}"
        )));
    }
    Ok(())
}

/// Inspects an `.mpk` archive (either native `!MPK` binary format or legacy ZIP `.mpk`).
pub fn inspect_mpk(path: &Path) -> CkResult<Vec<MpkEntryInfo>> {
    let mut file = File::open(path)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < 4 {
        return Err(CkError::invalid_format("mpk", "file too small (< 4 bytes)"));
    }

    let mut magic = [0u8; 4];
    read_exact_at(&mut file, 0, &mut magic)?;

    if is_zip_magic(&magic) {
        file.seek(SeekFrom::Start(0))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CkError::invalid_format("mpk-zip", e.to_string()))?;
        let mut entries = Vec::with_capacity(archive.len());
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| CkError::invalid_format("mpk-zip", e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            entries.push(MpkEntryInfo {
                path: entry.name().to_string(),
                compress: match entry.compression() {
                    zip::CompressionMethod::Stored => MPK_COMPRESS_NONE,
                    _ => MPK_COMPRESS_ZLIB,
                },
                offset: entry.data_start(),
                size: entry.size(),
                compressed_size: Some(entry.compressed_size()),
            });
        }
        return Ok(entries);
    }

    if &magic != MPK_MAGIC {
        return Err(CkError::invalid_format(
            "mpk",
            format!("invalid MPK magic: {:02X?}", magic),
        ));
    }
    if file_len < MPK_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "mpk",
            format!("file too small for MPK header ({file_len} < {MPK_HEADER_SIZE})"),
        ));
    }

    let mut hdr = [0u8; MPK_HEADER_SIZE as usize];
    read_exact_at(&mut file, 0, &mut hdr)?;

    let expected_crc = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    let files_count = u32::from_le_bytes([hdr[2044], hdr[2045], hdr[2046], hdr[2047]]) as u64;

    verify_mpk_crc(&mut file, expected_crc)?;

    let table_end = files_count
        .checked_mul(MPK_ENTRY_SIZE)
        .and_then(|v| v.checked_add(MPK_HEADER_SIZE))
        .ok_or_else(|| CkError::invalid_format("mpk", "file entry table overflow"))?;
    if table_end > file_len {
        return Err(CkError::invalid_format(
            "mpk",
            format!("MPK entry table exceeds file size ({table_end} > {file_len})"),
        ));
    }

    let mut entries = Vec::with_capacity(files_count as usize);
    for idx in 0..files_count {
        let mut rec = [0u8; MPK_ENTRY_SIZE as usize];
        read_exact_at(&mut file, MPK_HEADER_SIZE + idx * MPK_ENTRY_SIZE, &mut rec)?;
        if &rec[0..2] != MPK_ENTRY_MAGIC {
            return Err(CkError::invalid_format(
                "mpk",
                format!("invalid MPK entry magic at index {idx}"),
            ));
        }

        let entry_path = cstr_from_bytes(&rec[2..492]);
        let compress = read_u32_le(&rec, 492);
        let offset = read_u64_le(&rec, 496);
        let size = read_u64_le(&rec, 504);

        let end = offset
            .checked_add(size)
            .ok_or_else(|| CkError::invalid_format("mpk", "entry payload overflow"))?;
        if end > file_len {
            return Err(CkError::invalid_format(
                "mpk",
                format!("entry '{entry_path}' exceeds file bounds ({end} > {file_len})"),
            ));
        }

        entries.push(MpkEntryInfo {
            path: entry_path,
            compressed_size: Some(size),
            compress,
            offset,
            size,
        });
    }

    Ok(entries)
}

/// Extracts an `.mpk` archive (binary `!MPK` or legacy ZIP `.mpk`) into `out_dir`.
pub fn extract_mpk(src: &Path, out_dir: &Path) -> CkResult<Vec<PathBuf>> {
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    if file_len < 4 {
        return Err(CkError::invalid_format("mpk", "file too small (< 4 bytes)"));
    }

    let mut magic = [0u8; 4];
    read_exact_at(&mut file, 0, &mut magic)?;
    fs::create_dir_all(out_dir)?;

    if is_zip_magic(&magic) {
        file.seek(SeekFrom::Start(0))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CkError::invalid_format("mpk-zip", e.to_string()))?;
        let mut extracted = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| CkError::invalid_format("mpk-zip", e.to_string()))?;
            let rel = entry.name().to_string();
            let dest = sanitize_rel_path(out_dir, &rel)?;
            if entry.is_dir() {
                fs::create_dir_all(&dest)?;
                continue;
            }
            ensure_parent_dir(&dest)?;
            let mut out = File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
            extracted.push(dest);
        }
        return Ok(extracted);
    }

    let entries = inspect_mpk(src)?;
    let mut extracted = Vec::with_capacity(entries.len());

    for entry in entries {
        let dest = sanitize_rel_path(out_dir, &entry.path)?;
        ensure_parent_dir(&dest)?;
        file.seek(SeekFrom::Start(entry.offset))?;
        let limited = (&mut file).take(entry.size);
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);

        match entry.compress {
            MPK_COMPRESS_NONE => {
                std::io::copy(&mut limited.take(entry.size), &mut out)?;
            }
            MPK_COMPRESS_ZLIB => {
                let mut dec = ZlibDecoder::new(limited);
                std::io::copy(&mut dec, &mut out)?;
            }
            MPK_COMPRESS_ZSTD => {
                let mut dec = zstd::stream::Decoder::new(limited)?;
                std::io::copy(&mut dec, &mut out)?;
            }
            other => {
                return Err(CkError::Unsupported(format!(
                    "unsupported MPK compression method: {other}"
                )));
            }
        }
        out.flush()?;
        extracted.push(dest);
    }

    Ok(extracted)
}

/// Packs all files in `src_dir` into a binary `!MPK` archive at `out_mpk`.
/// Returns the number of packed files.
pub fn pack_mpk(src_dir: &Path, out_mpk: &Path) -> CkResult<usize> {
    if !src_dir.is_dir() {
        return Err(CkError::NotFound(format!(
            "MPK source directory not found: {}",
            src_dir.display()
        )));
    }

    let mut rel_paths: Vec<String> = Vec::new();
    for entry in WalkDir::new(src_dir).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(src_dir)
            .map_err(|e| CkError::Other(e.to_string()))?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.len() >= 490 {
            return Err(CkError::InvalidArgument(format!(
                "MPK relative path exceeds 489 bytes: {rel_str}"
            )));
        }
        rel_paths.push(rel_str);
    }
    rel_paths.sort();

    let files_count = u32::try_from(rel_paths.len())
        .map_err(|_| CkError::InvalidArgument("too many files for MPK".to_string()))?;

    let mut cur_offset = MPK_HEADER_SIZE + (rel_paths.len() as u64) * MPK_ENTRY_SIZE;
    let mut entry_table = Vec::with_capacity(rel_paths.len() * MPK_ENTRY_SIZE as usize);
    let mut compressed_blobs: Vec<Vec<u8>> = Vec::with_capacity(rel_paths.len());

    for rel in &rel_paths {
        let src_path = sanitize_rel_path(src_dir, rel)?;
        let raw = fs::read(&src_path)?;
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&raw)?;
        let compressed = enc.finish()?;

        let mut rec = [0u8; MPK_ENTRY_SIZE as usize];
        rec[0..2].copy_from_slice(MPK_ENTRY_MAGIC);
        let pbytes = rel.as_bytes();
        rec[2..2 + pbytes.len()].copy_from_slice(pbytes);
        rec[492..496].copy_from_slice(&MPK_COMPRESS_ZLIB.to_le_bytes());
        rec[496..504].copy_from_slice(&cur_offset.to_le_bytes());
        rec[504..512].copy_from_slice(&(compressed.len() as u64).to_le_bytes());

        cur_offset = cur_offset
            .checked_add(compressed.len() as u64)
            .ok_or_else(|| CkError::InvalidArgument("MPK total size overflow".to_string()))?;
        entry_table.extend_from_slice(&rec);
        compressed_blobs.push(compressed);
    }

    let mut crc = Crc32Hasher::new();
    crc.update(&entry_table);
    for blob in &compressed_blobs {
        crc.update(blob);
    }
    let crc32 = crc.finalize();

    let mut hdr = [0u8; MPK_HEADER_SIZE as usize];
    hdr[0..4].copy_from_slice(MPK_MAGIC);
    hdr[4..8].copy_from_slice(&1u32.to_le_bytes()); // version = 1
    hdr[8..12].copy_from_slice(&crc32.to_le_bytes());
    if let Some(dir_name) = src_dir.file_name().and_then(|s| s.to_str()) {
        let nb = dir_name.as_bytes();
        let copy_len = nb.len().min(255);
        hdr[172..172 + copy_len].copy_from_slice(&nb[..copy_len]);
    }
    hdr[2044..2048].copy_from_slice(&files_count.to_le_bytes());

    ensure_parent_dir(out_mpk)?;
    let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(out_mpk)?);
    out.write_all(&hdr)?;
    out.write_all(&entry_table)?;
    for blob in &compressed_blobs {
        out.write_all(blob)?;
    }
    out.flush()?;

    Ok(rel_paths.len())
}

// ============================================================================
// 10. Safe TAR Extractor (zip-slip / path traversal protected)
// ============================================================================

fn validate_tar_rel_path(out_dir: &Path, raw_path: &Path) -> CkResult<PathBuf> {
    let raw_str = raw_path.to_string_lossy();
    if raw_str.starts_with('/') || raw_str.starts_with('\\') {
        return Err(CkError::InvalidPath(raw_path.to_path_buf()));
    }
    // Reject Windows drive prefixes or embedded parent traversal even across separators
    let normalized = raw_str.replace('\\', "/");
    for seg in normalized.split('/') {
        if seg == ".." || seg.contains(':') {
            return Err(CkError::InvalidPath(raw_path.to_path_buf()));
        }
    }
    for comp in raw_path.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CkError::InvalidPath(raw_path.to_path_buf()));
            }
        }
    }
    sanitize_rel_path(out_dir, &normalized)
}

fn validate_tar_link_target(entry_rel: &Path, target: &Path) -> CkResult<()> {
    let target_str = target.to_string_lossy();
    if target_str.starts_with('/') || target_str.starts_with('\\') {
        return Err(CkError::InvalidPath(target.to_path_buf()));
    }
    let norm_target = target_str.replace('\\', "/");
    if norm_target.split('/').any(|s| s.contains(':')) {
        return Err(CkError::InvalidPath(target.to_path_buf()));
    }

    // Lexical resolution relative to entry's parent directory inside archive root
    let mut stack: Vec<String> = Vec::new();
    if let Some(parent) = entry_rel.parent() {
        for comp in parent.components() {
            if let Component::Normal(s) = comp {
                stack.push(s.to_string_lossy().into_owned());
            }
        }
    }
    for seg in norm_target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(CkError::InvalidPath(target.to_path_buf()));
                }
            }
            other => stack.push(other.to_string()),
        }
    }
    Ok(())
}

const XZ_MAGIC: [u8; 6] = [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00];
const BZIP2_MAGIC: [u8; 3] = *b"BZh";

struct ProgressReader<'a, R> {
    inner: R,
    total_bytes: u64,
    bytes_read: u64,
    last_reported_pct: f32,
    current_label: Arc<Mutex<String>>,
    canceled_flag: Arc<AtomicBool>,
    sink: &'a dyn ProgressSink,
}

impl<'a, R> ProgressReader<'a, R> {
    fn new(
        inner: R,
        total_bytes: u64,
        current_label: Arc<Mutex<String>>,
        canceled_flag: Arc<AtomicBool>,
        sink: &'a dyn ProgressSink,
    ) -> Self {
        Self {
            inner,
            total_bytes,
            bytes_read: 0,
            last_reported_pct: -1.0,
            current_label,
            canceled_flag,
            sink,
        }
    }
}

impl<R: Read> Read for ProgressReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.sink.check_canceled().is_err() {
            self.canceled_flag.store(true, Ordering::SeqCst);
            // Avoid ErrorKind::Interrupted because std::io::Read::read_exact retries on EINTR.
            return Err(std::io::Error::other("canceled"));
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.bytes_read = self.bytes_read.saturating_add(n as u64);
            if self.total_bytes > 0 {
                let pct = ((self.bytes_read as f64 / self.total_bytes as f64) * 100.0)
                    .clamp(0.0, 100.0) as f32;
                if (pct - self.last_reported_pct) >= 0.5 || self.bytes_read >= self.total_bytes {
                    let label = self
                        .current_label
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_else(|e| e.into_inner().clone());
                    self.sink.progress(Some(pct), &label);
                    self.last_reported_pct = pct;
                }
            }
        }
        Ok(n)
    }
}

fn create_tar_hardlink(source: &Path, dest: &Path) -> CkResult<()> {
    ensure_parent_dir(dest)?;
    if fs::symlink_metadata(dest).is_ok() {
        fs::remove_file(dest)?;
    }
    fs::hard_link(source, dest)?;
    Ok(())
}

fn extract_tar_reader<R: Read>(
    reader: R,
    out_dir: &Path,
    current_label: &Arc<Mutex<String>>,
    sink: &dyn ProgressSink,
) -> CkResult<usize> {
    fs::create_dir_all(out_dir)?;
    let mut archive = tar::Archive::new(reader);
    let mut extracted_count = 0usize;
    let mut regular_files = HashSet::new();
    let mut pending: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();

    for entry_res in archive.entries()? {
        sink.check_canceled()?;
        let mut entry = entry_res?;
        let entry_type = entry.header().entry_type();

        // Reject device/FIFO entries
        if entry_type.is_block_special()
            || entry_type.is_character_special()
            || entry_type.is_fifo()
        {
            return Err(CkError::InvalidPath(
                entry.path().map(|p| p.into_owned()).unwrap_or_default(),
            ));
        }

        let rel_path = entry.path()?.into_owned();
        let display_rel = rel_path.to_string_lossy().replace('\\', "/");
        if let Ok(mut guard) = current_label.lock() {
            *guard = format!("Extracting {display_rel}");
        }
        let dest = validate_tar_rel_path(out_dir, &rel_path)?;

        if entry_type.is_symlink() || entry_type.is_hard_link() {
            let link_target = entry
                .link_name()?
                .ok_or_else(|| CkError::InvalidPath(rel_path.clone()))?
                .into_owned();
            validate_tar_link_target(&rel_path, &link_target)?;
            if entry_type.is_hard_link() {
                let resolved_src = validate_tar_rel_path(out_dir, &link_target)?;
                if dest == resolved_src {
                    return Err(CkError::InvalidPath(dest));
                }
                if regular_files.contains(&resolved_src) {
                    create_tar_hardlink(&resolved_src, &dest)?;
                    regular_files.insert(dest);
                    extracted_count += 1;
                } else {
                    pending.entry(resolved_src).or_default().push(dest);
                }
            } else {
                #[cfg(unix)]
                {
                    ensure_parent_dir(&dest)?;
                    if dest.exists() {
                        let _ = fs::remove_file(&dest);
                    }
                    std::os::unix::fs::symlink(&link_target, &dest)?;
                    extracted_count += 1;
                }
                #[cfg(not(unix))]
                {
                    // On Windows, symlink creation often requires elevated privileges;
                    // validated safe symlinks are skipped gracefully with a warning.
                    sink.warn(&format!(
                        "Skipping symlink '{}' -> '{}' on Windows",
                        rel_path.display(),
                        link_target.display()
                    ));
                }
            }
            continue;
        }

        if entry_type.is_dir() {
            fs::create_dir_all(&dest)?;
            continue;
        }

        if entry_type.is_file() {
            ensure_parent_dir(&dest)?;
            let write_res: CkResult<()> = (|| {
                let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
                stream_copy_cancel(&mut entry, &mut out, sink)?;
                out.flush()?;
                Ok(())
            })();
            if let Err(err) = write_res {
                let _ = fs::remove_file(&dest);
                return Err(err);
            }
            regular_files.insert(dest);
            extracted_count += 1;
        }
    }

    // Resolve chains in dependency order. A pre-existing file outside the archive
    // must never be taken as the source of an unresolved forward link.
    let mut ready: Vec<_> = pending
        .keys()
        .filter(|p| regular_files.contains(*p))
        .cloned()
        .collect();
    while let Some(source) = ready.pop() {
        if let Some(destinations) = pending.remove(&source) {
            for dest in destinations {
                sink.check_canceled()?;
                create_tar_hardlink(&source, &dest)?;
                extracted_count += 1;
                ready.push(dest);
            }
        }
    }
    if let Some(target) = pending.keys().next() {
        return Err(CkError::NotFound(format!(
            "unresolved TAR hardlink target: {}",
            target.display()
        )));
    }
    Ok(extracted_count)
}

/// Safely extracts a `.tar`, `.tar.gz`/`.tgz`, `.tar.zst`, `.tar.xz`, or `.tar.bz2` archive
/// while reporting streaming compressed-byte progress and blocking zip-slip, absolute paths,
/// unsafe symlinks/hardlinks, and device nodes.
pub fn extract_tar_safe(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<usize> {
    sink.check_canceled()?;
    let total_bytes = fs::metadata(src)?.len();
    let mut probe = [0u8; 6];
    let probe_len = {
        let mut f = File::open(src)?;
        f.read(&mut probe)?
    };

    let current_label = Arc::new(Mutex::new("Extracting TAR archive".to_string()));
    let canceled_flag = Arc::new(AtomicBool::new(false));
    let raw_file = File::open(src)?;
    let progress_reader = ProgressReader::new(
        raw_file,
        total_bytes,
        Arc::clone(&current_label),
        Arc::clone(&canceled_flag),
        sink,
    );
    let buffered = BufReader::with_capacity(COPY_BUF_SIZE, progress_reader);

    let result: CkResult<usize> = if probe_len >= 2 && probe[0] == 0x1F && probe[1] == 0x8B {
        let dec = MultiGzDecoder::new(buffered);
        extract_tar_reader(dec, out_dir, &current_label, sink)
    } else if probe_len >= 4 && probe[..4] == ZSTD_MAGIC {
        zstd::stream::Decoder::new(buffered)
            .map_err(CkError::from)
            .and_then(|dec| extract_tar_reader(dec, out_dir, &current_label, sink))
    } else if probe_len >= 6 && probe == XZ_MAGIC {
        let dec = XzReader::new(buffered, true);
        extract_tar_reader(dec, out_dir, &current_label, sink)
    } else if probe_len >= 3 && probe[..3] == BZIP2_MAGIC {
        let dec = MultiBzDecoder::new(buffered);
        extract_tar_reader(dec, out_dir, &current_label, sink)
    } else {
        extract_tar_reader(buffered, out_dir, &current_label, sink)
    };

    match result {
        Ok(count) => {
            sink.progress(Some(100.0), "TAR extraction complete");
            Ok(count)
        }
        Err(CkError::Canceled) => Err(CkError::Canceled),
        Err(_) if canceled_flag.load(Ordering::SeqCst) || sink.cancel_token().is_canceled() => {
            Err(CkError::Canceled)
        }
        Err(CkError::Io(e))
            if e.kind() == std::io::ErrorKind::Interrupted && sink.check_canceled().is_err() =>
        {
            Err(CkError::Canceled)
        }
        Err(e) => Err(e),
    }
}

// ============================================================================
// 11. Trim Raw Image
// ============================================================================

/// Trims trailing zero blocks from a raw image, aligning the resulting size up to `align_bytes`.
/// When `dst` is `None`, trims `src` in-place. Returns `(old_size, new_size)`.
pub fn trim_raw_image(
    src: &Path,
    dst: Option<&Path>,
    align_bytes: u64,
    sink: &dyn ProgressSink,
) -> CkResult<(u64, u64)> {
    sink.check_canceled()?;
    let mut reader = File::open(src)?;
    let old_size = reader.seek(SeekFrom::End(0))?;
    let mut pos = old_size;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut last_nonzero_end = 0u64;

    while pos > 0 {
        sink.check_canceled()?;
        let chunk_len = pos.min(buf.len() as u64) as usize;
        let chunk_start = pos - chunk_len as u64;
        reader.seek(SeekFrom::Start(chunk_start))?;
        reader.read_exact(&mut buf[..chunk_len])?;

        if let Some(last_nz) = buf[..chunk_len].iter().rposition(|&b| b != 0) {
            last_nonzero_end = chunk_start + last_nz as u64 + 1;
            break;
        }
        pos = chunk_start;
        sink.progress(
            Some(((old_size - pos) as f32 / old_size as f32) * 50.0),
            "Scanning trailing zeros...",
        );
    }

    let new_size = if align_bytes > 1 {
        align_up(last_nonzero_end, align_bytes).min(old_size)
    } else {
        last_nonzero_end
    };

    sink.check_canceled()?;
    let target = dst.unwrap_or(src);
    if dst.is_none() || same_file_identity(src, target) {
        if old_size != new_size {
            let file = OpenOptions::new().write(true).open(target)?;
            sink.check_canceled()?;
            file.set_len(new_size)?;
            file.sync_all()?;
        }
    } else {
        let mut temp = temp_file_for(target)?;
        reader.rewind()?;
        copy_exact_stream(&mut reader, temp.as_file_mut(), new_size, sink)?;
        temp.as_file().sync_all()?;
        sink.check_canceled()?;
        persist_temp_file(temp, target)?;
    }

    sink.progress(Some(100.0), "Trim complete");
    Ok((old_size, new_size))
}

// ============================================================================
// 12. Merge Qualcomm rawprogram*.xml
// ============================================================================

const ANDROID_SPARSE_MAGIC: u32 = 0xED26_FF3A;
const SPARSE_CHUNK_RAW: u16 = 0xCAC1;
const SPARSE_CHUNK_FILL: u16 = 0xCAC2;
const SPARSE_CHUNK_DONT_CARE: u16 = 0xCAC3;
const SPARSE_CHUNK_CRC32: u16 = 0xCAC4;

#[derive(Debug, Clone)]
struct RawProgramEntry {
    label: String,
    filename: String,
    sector_size: u64,
    file_sector_offset: u64,
    start_sector: u64,
    num_partition_sectors: u64,
}

fn parse_attr(tag: &str, name: &str) -> Option<String> {
    let pattern = format!(
        r#"(?i)\b{}\s*=\s*(?:"([^"]*)"|'([^']*)')"#,
        regex::escape(name)
    );
    let re = Regex::new(&pattern).ok()?;
    let caps = re.captures(tag)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str().trim().to_string())
}

fn parse_u64_attr(val: Option<String>) -> Option<u64> {
    let s = val?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u64>().ok()
    }
}

fn infer_multipart_group(entry: &RawProgramEntry) -> String {
    if !entry.label.is_empty() {
        return entry.label.clone();
    }
    let stem = Path::new(&entry.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&entry.filename);
    if let Some((prefix, suffix)) = stem.rsplit_once('_') {
        if !prefix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return prefix.to_string();
        }
    }
    stem.to_string()
}

fn write_sparse_into_raw(
    src: &mut File,
    src_offset: u64,
    dst: &mut File,
    dst_base_offset: u64,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    src.seek(SeekFrom::Start(src_offset))?;
    let magic = src.read_u32::<LittleEndian>()?;
    if magic != ANDROID_SPARSE_MAGIC {
        return Err(CkError::invalid_format(
            "sparse",
            "invalid Android sparse magic",
        ));
    }
    let _major = src.read_u16::<LittleEndian>()?;
    let _minor = src.read_u16::<LittleEndian>()?;
    let file_hdr_sz = src.read_u16::<LittleEndian>()? as u64;
    let chunk_hdr_sz = src.read_u16::<LittleEndian>()? as u64;
    let blk_sz = src.read_u32::<LittleEndian>()? as u64;
    let total_blks = src.read_u32::<LittleEndian>()? as u64;
    let total_chunks = src.read_u32::<LittleEndian>()?;
    let _checksum = src.read_u32::<LittleEndian>()?;

    if file_hdr_sz < 28 || chunk_hdr_sz < 12 || blk_sz == 0 {
        return Err(CkError::invalid_format(
            "sparse",
            "invalid sparse header sizes",
        ));
    }
    if file_hdr_sz > 28 {
        src.seek(SeekFrom::Current((file_hdr_sz - 28) as i64))?;
    }

    let mut cur_out = dst_base_offset;
    for _ in 0..total_chunks {
        sink.check_canceled()?;
        let chunk_type = src.read_u16::<LittleEndian>()?;
        let _reserved = src.read_u16::<LittleEndian>()?;
        let chunk_blks = src.read_u32::<LittleEndian>()? as u64;
        let total_sz = src.read_u32::<LittleEndian>()? as u64;
        if chunk_hdr_sz > 12 {
            src.seek(SeekFrom::Current((chunk_hdr_sz - 12) as i64))?;
        }
        let payload_sz = total_sz.checked_sub(chunk_hdr_sz).ok_or_else(|| {
            CkError::invalid_format("sparse", "chunk total_sz smaller than chunk header")
        })?;
        let out_bytes = chunk_blks
            .checked_mul(blk_sz)
            .ok_or_else(|| CkError::invalid_format("sparse", "chunk byte size overflow"))?;

        let next_out = cur_out
            .checked_add(out_bytes)
            .ok_or_else(|| CkError::invalid_format("sparse", "chunk output offset overflow"))?;
        match chunk_type {
            SPARSE_CHUNK_RAW => {
                if payload_sz < out_bytes {
                    return Err(CkError::invalid_format(
                        "sparse",
                        "RAW chunk payload smaller than output size",
                    ));
                }
                dst.seek(SeekFrom::Start(cur_out))?;
                copy_exact_stream(src, dst, out_bytes, sink)?;
                if payload_sz > out_bytes {
                    src.seek(SeekFrom::Current((payload_sz - out_bytes) as i64))?;
                }
                cur_out = next_out;
            }
            SPARSE_CHUNK_FILL => {
                if payload_sz < 4 {
                    return Err(CkError::invalid_format(
                        "sparse",
                        "FILL chunk missing value",
                    ));
                }
                let fill_val = src.read_u32::<LittleEndian>()?;
                if payload_sz > 4 {
                    src.seek(SeekFrom::Current((payload_sz - 4) as i64))?;
                }
                dst.seek(SeekFrom::Start(cur_out))?;
                let pattern = fill_val.to_le_bytes();
                let mut fill_buf = vec![0u8; COPY_BUF_SIZE];
                for chunk in fill_buf.as_chunks_mut::<4>().0 {
                    *chunk = pattern;
                }
                let mut rem = out_bytes;
                while rem > 0 {
                    sink.check_canceled()?;
                    let n = rem.min(fill_buf.len() as u64) as usize;
                    dst.write_all(&fill_buf[..n])?;
                    rem -= n as u64;
                }
                cur_out = next_out;
            }
            SPARSE_CHUNK_DONT_CARE => {
                if payload_sz > 0 {
                    src.seek(SeekFrom::Current(payload_sz as i64))?;
                }
                cur_out = next_out;
            }
            SPARSE_CHUNK_CRC32 => {
                if payload_sz > 0 {
                    src.seek(SeekFrom::Current(payload_sz as i64))?;
                }
            }
            other => {
                return Err(CkError::invalid_format(
                    "sparse",
                    format!("unknown sparse chunk type 0x{other:04X}"),
                ));
            }
        }
    }

    let expected_end = dst_base_offset
        .checked_add(total_blks * blk_sz)
        .ok_or_else(|| CkError::invalid_format("sparse", "image size overflow"))?;
    Ok(cur_out.max(expected_end))
}

/// Parses a Qualcomm `rawprogram*.xml` and merges multi-part sparse/raw partitions into `out_dir`.
pub fn merge_qcom_rawprogram(
    xml_path: &Path,
    image_dir: &Path,
    out_dir: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let xml = fs::read_to_string(xml_path)?;
    let tag_re = Regex::new(r"(?is)<program\b[^>]*>").map_err(|e| CkError::Other(e.to_string()))?;

    let mut groups: HashMap<String, Vec<RawProgramEntry>> = HashMap::new();
    let mut group_order: Vec<String> = Vec::new();

    for m in tag_re.find_iter(&xml) {
        let tag = m.as_str();
        let filename = match parse_attr(tag, "filename") {
            Some(f) if !f.is_empty() => f,
            _ => continue,
        };
        let Some(start_sector) = parse_u64_attr(parse_attr(tag, "start_sector")) else {
            continue;
        };
        let sector_size = parse_u64_attr(parse_attr(tag, "SECTOR_SIZE_IN_BYTES")).unwrap_or(4096);
        if sector_size == 0 {
            continue;
        }
        let file_sector_offset = parse_u64_attr(parse_attr(tag, "file_sector_offset")).unwrap_or(0);
        let num_partition_sectors =
            parse_u64_attr(parse_attr(tag, "num_partition_sectors")).unwrap_or(0);
        let label = parse_attr(tag, "label").unwrap_or_default();

        let entry = RawProgramEntry {
            label,
            filename,
            sector_size,
            file_sector_offset,
            start_sector,
            num_partition_sectors,
        };
        let key = infer_multipart_group(&entry);
        if !groups.contains_key(&key) {
            group_order.push(key.clone());
        }
        groups.entry(key).or_default().push(entry);
    }

    fs::create_dir_all(out_dir)?;
    // Validate all inputs before publishing any group. A group may replace one
    // of its own parts after the last read, but must not overwrite another group.
    let mut inputs = Vec::new();
    for (key, parts) in &groups {
        for part in parts {
            sink.check_canceled()?;
            let path = sanitize_rel_path(image_dir, &part.filename)?;
            if parts.len() >= 2 && !path.is_file() {
                return Err(CkError::NotFound(format!(
                    "rawprogram partition chunk not found: {}",
                    path.display()
                )));
            }
            inputs.push((key.clone(), path));
        }
    }
    let mut outputs = Vec::new();
    let mut plans = Vec::new();
    let mut names = HashSet::new();
    for key in group_order {
        sink.check_canceled()?;
        let mut parts = match groups.remove(&key) {
            Some(p) if p.len() >= 2 => p,
            _ => continue,
        };
        parts.sort_by_key(|p| (p.start_sector, p.file_sector_offset));

        let base_sector = parts[0].start_sector;
        let safe_name = sanitize_single_filename(&format!("{key}.img"))?;
        let out_path = sanitize_rel_path(out_dir, &safe_name)?;
        let name_key = if cfg!(windows) {
            safe_name.to_lowercase()
        } else {
            safe_name.clone()
        };
        if !names.insert(name_key)
            || same_file_identity(xml_path, &out_path)
            || inputs
                .iter()
                .any(|(owner, path)| same_file_identity(path, &out_path) && owner != &key)
        {
            return Err(CkError::InvalidArgument(format!(
                "rawprogram output conflicts with another input or output: {}",
                out_path.display()
            )));
        }
        plans.push((out_path, safe_name, parts, base_sector));
    }

    let mut staged = Vec::new();
    for (out_path, safe_name, parts, base_sector) in plans {
        sink.check_canceled()?;
        let mut temp = temp_file_for(&out_path)?;
        let out_file = temp.as_file_mut();
        let mut max_end = 0u64;
        for part in &parts {
            sink.check_canceled()?;
            let src_path = sanitize_rel_path(image_dir, &part.filename)?;
            let mut src_file = File::open(&src_path)?;
            let src_len = src_file.seek(SeekFrom::End(0))?;
            let src_off = part
                .file_sector_offset
                .checked_mul(part.sector_size)
                .ok_or_else(|| {
                    CkError::invalid_format("rawprogram", "file_sector_offset overflow")
                })?;
            if src_off > src_len {
                return Err(CkError::invalid_format(
                    "rawprogram",
                    format!(
                        "file_sector_offset exceeds chunk file size for {}",
                        part.filename
                    ),
                ));
            }

            let dst_off = part
                .start_sector
                .saturating_sub(base_sector)
                .checked_mul(part.sector_size)
                .ok_or_else(|| CkError::invalid_format("rawprogram", "start_sector overflow"))?;

            sink.info(&format!(
                "Merging {} -> {} at byte offset {dst_off}",
                part.filename, safe_name
            ));

            let mut magic_buf = [0u8; 4];
            let is_sparse = if src_len - src_off >= 4 {
                read_exact_at(&mut src_file, src_off, &mut magic_buf)?;
                u32::from_le_bytes(magic_buf) == ANDROID_SPARSE_MAGIC
            } else {
                false
            };

            let part_end = if is_sparse {
                write_sparse_into_raw(&mut src_file, src_off, out_file, dst_off, sink)?
            } else {
                let avail = src_len - src_off;
                let to_copy = if part.num_partition_sectors > 0 {
                    avail.min(part.num_partition_sectors.saturating_mul(part.sector_size))
                } else {
                    avail
                };
                src_file.seek(SeekFrom::Start(src_off))?;
                out_file.seek(SeekFrom::Start(dst_off))?;
                copy_exact_stream(&mut src_file, out_file, to_copy, sink)?;
                dst_off.checked_add(to_copy).ok_or_else(|| {
                    CkError::invalid_format("rawprogram", "output extent overflow")
                })?
            };

            let declared_end = part
                .num_partition_sectors
                .checked_mul(part.sector_size)
                .and_then(|n| dst_off.checked_add(n))
                .ok_or_else(|| CkError::invalid_format("rawprogram", "declared extent overflow"))?;
            max_end = max_end.max(part_end).max(declared_end);
        }

        // If merged output contains an ext4 superblock at offset 1024, extend to full fs size if needed
        if max_end >= 1082 {
            let mut sb = [0u8; 64];
            if read_exact_at(out_file, 1024, &mut sb).is_ok() && sb[56] == 0x53 && sb[57] == 0xEF {
                let total_blocks = u32::from_le_bytes([sb[4], sb[5], sb[6], sb[7]]) as u64;
                let log_blk = u32::from_le_bytes([sb[24], sb[25], sb[26], sb[27]]);
                if log_blk <= 6 {
                    let blk_size = 1024u64 << log_blk;
                    if let Some(ext4_size) = total_blocks.checked_mul(blk_size) {
                        max_end = max_end.max(ext4_size);
                    }
                }
            }
        }

        let cur_len = out_file.seek(SeekFrom::End(0))?;
        if cur_len < max_end {
            out_file.set_len(max_end)?;
        }
        out_file.sync_all()?;
        staged.push((temp, out_path));
    }

    sink.check_canceled()?;
    for (temp, out_path) in staged {
        persist_temp_file(temp, &out_path)?;
        outputs.push(out_path);
    }

    sink.progress(Some(100.0), "Qualcomm rawprogram merge complete");
    Ok(outputs)
}

// ============================================================================
// 13. Rockchip RKFW / RKAF Firmware (pure-Rust afptool replacement)
// ============================================================================

const RKFW_MAGIC: &[u8; 4] = b"RKFW";
const RKAF_MAGIC: &[u8; 4] = b"RKAF";
const RKAF_PARM_MAGIC: &[u8; 4] = b"PARM";
const RKFW_MIN_HEADER_SIZE: u64 = 41;
const RKAF_HEADER_PREFIX_SIZE: u64 = 140;
const RKAF_PART_ENTRY_SIZE: u64 = 112;
const RKAF_ALIGN: u64 = 2048;
const RKAF_MAX_PARTS: usize = 4096;
const RKAF_MD5_FOOTER_LEN: u64 = 32;
const RK_MAX_RECURSION_DEPTH: u8 = 4;

/// Extracts a Rockchip `RKFW` container (bootloader + nested `RKAF` update image recursively)
/// or a direct `RKAF` update image (`update.img`) to `out_dir`.
pub fn extract_rk_firmware(
    src: &Path,
    out_dir: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let mut file = File::open(src)?;
    let file_len = file.seek(SeekFrom::End(0))?;
    extract_rk_firmware_slice(&mut file, 0, file_len, out_dir, 0, sink)
}

fn extract_rk_firmware_slice(
    file: &mut File,
    base_offset: u64,
    slice_len: u64,
    out_dir: &Path,
    depth: u8,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    if depth > RK_MAX_RECURSION_DEPTH {
        return Err(CkError::invalid_format(
            "rkfw",
            "nested Rockchip firmware recursion depth exceeded",
        ));
    }
    if slice_len < 4 {
        return Err(CkError::invalid_format(
            "rkfw",
            format!("file too small ({slice_len} bytes)"),
        ));
    }

    let mut magic = [0u8; 4];
    read_exact_at(file, base_offset, &mut magic)?;

    if &magic == RKFW_MAGIC {
        extract_rkfw_slice(file, base_offset, slice_len, out_dir, depth, sink)
    } else if &magic == RKAF_MAGIC {
        extract_rkaf_slice(file, base_offset, slice_len, out_dir, depth, sink)
    } else {
        Err(CkError::invalid_format(
            "rkfw",
            format!(
                "unrecognized Rockchip firmware magic: {:02X?} (expected RKFW or RKAF)",
                magic
            ),
        ))
    }
}

fn extract_rkfw_slice(
    file: &mut File,
    base_offset: u64,
    slice_len: u64,
    out_dir: &Path,
    depth: u8,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    if slice_len < RKFW_MIN_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "rkfw",
            format!("RKFW header truncated ({slice_len} bytes < {RKFW_MIN_HEADER_SIZE})"),
        ));
    }

    let mut hdr = [0u8; RKFW_MIN_HEADER_SIZE as usize];
    read_exact_at(file, base_offset, &mut hdr)?;

    let loader_offset = read_u32_le(&hdr, 25) as u64;
    let loader_size = read_u32_le(&hdr, 29) as u64;
    let image_offset = read_u32_le(&hdr, 33) as u64;
    let image_size = read_u32_le(&hdr, 37) as u64;

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();

    if loader_size > 0 {
        sink.check_canceled()?;
        let loader_end = loader_offset
            .checked_add(loader_size)
            .ok_or_else(|| CkError::invalid_format("rkfw", "bootloader offset overflow"))?;
        if loader_end > slice_len {
            return Err(CkError::invalid_format(
                "rkfw",
                format!("bootloader region ({loader_offset}..{loader_end}) exceeds image bounds ({slice_len})"),
            ));
        }

        let boot_dest = sanitize_rel_path(out_dir, "boot.bin")?;
        ensure_parent_dir(&boot_dest)?;
        sink.progress(
            Some(5.0),
            &format!("Extracting RKFW bootloader ({loader_size} bytes)"),
        );

        let abs_loader = base_offset.checked_add(loader_offset).ok_or_else(|| {
            CkError::invalid_format("rkfw", "bootloader absolute offset overflow")
        })?;
        file.seek(SeekFrom::Start(abs_loader))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&boot_dest)?);
        copy_exact_stream(file, &mut out, loader_size, sink)?;
        out.flush()?;
        extracted.push(boot_dest);
    }

    if image_offset >= slice_len {
        return Err(CkError::invalid_format(
            "rkfw",
            format!("RKFW embedded image offset ({image_offset}) out of bounds ({slice_len})"),
        ));
    }

    let eff_image_size = if image_size > 0 {
        let img_end = image_offset
            .checked_add(image_size)
            .ok_or_else(|| CkError::invalid_format("rkfw", "embedded image size overflow"))?;
        if img_end > slice_len {
            return Err(CkError::invalid_format(
                "rkfw",
                format!(
                    "embedded image region ({image_offset}..{img_end}) exceeds image bounds ({slice_len})"
                ),
            ));
        }
        image_size
    } else {
        slice_len - image_offset
    };

    if eff_image_size > 0 {
        let abs_img = base_offset.checked_add(image_offset).ok_or_else(|| {
            CkError::invalid_format("rkfw", "embedded image absolute offset overflow")
        })?;

        let mut inner_magic = [0u8; 4];
        let is_nested_rk = if eff_image_size >= 4 {
            read_exact_at(file, abs_img, &mut inner_magic)?;
            &inner_magic == RKAF_MAGIC || &inner_magic == RKFW_MAGIC
        } else {
            false
        };

        if is_nested_rk {
            let nested =
                extract_rk_firmware_slice(file, abs_img, eff_image_size, out_dir, depth + 1, sink)?;
            extracted.extend(nested);
        } else {
            let update_dest = sanitize_rel_path(out_dir, "update.img")?;
            ensure_parent_dir(&update_dest)?;
            sink.progress(
                Some(50.0),
                &format!("Extracting RKFW embedded image ({eff_image_size} bytes)"),
            );
            file.seek(SeekFrom::Start(abs_img))?;
            let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&update_dest)?);
            copy_exact_stream(file, &mut out, eff_image_size, sink)?;
            out.flush()?;
            extracted.push(update_dest);
        }
    }

    if depth == 0 {
        sink.progress(Some(100.0), "Rockchip RKFW extraction complete");
    }
    Ok(extracted)
}

fn extract_rkaf_slice(
    file: &mut File,
    base_offset: u64,
    slice_len: u64,
    out_dir: &Path,
    depth: u8,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    if slice_len < RKAF_HEADER_PREFIX_SIZE {
        return Err(CkError::invalid_format(
            "rkaf",
            format!("RKAF header truncated ({slice_len} bytes < {RKAF_HEADER_PREFIX_SIZE})"),
        ));
    }

    let mut hdr = [0u8; RKAF_HEADER_PREFIX_SIZE as usize];
    read_exact_at(file, base_offset, &mut hdr)?;

    if &hdr[0..4] != RKAF_MAGIC {
        return Err(CkError::invalid_format(
            "rkaf",
            format!("invalid RKAF magic: {:02X?}", &hdr[0..4]),
        ));
    }

    let _declared_len = read_u32_le(&hdr, 4) as u64;
    let num_parts = read_u32_le(&hdr, 136) as usize;
    if num_parts == 0 || num_parts > RKAF_MAX_PARTS {
        return Err(CkError::invalid_format(
            "rkaf",
            format!("invalid RKAF partition count: {num_parts}"),
        ));
    }

    let table_end = (num_parts as u64)
        .checked_mul(RKAF_PART_ENTRY_SIZE)
        .and_then(|v| v.checked_add(RKAF_HEADER_PREFIX_SIZE))
        .ok_or_else(|| CkError::invalid_format("rkaf", "partition table overflow"))?;
    if table_end > slice_len {
        return Err(CkError::invalid_format(
            "rkaf",
            format!("RKAF partition table exceeds image bounds ({table_end} > {slice_len})"),
        ));
    }

    fs::create_dir_all(out_dir)?;
    let mut extracted = Vec::new();

    for idx in 0..num_parts {
        sink.check_canceled()?;
        let entry_off = base_offset
            .checked_add(RKAF_HEADER_PREFIX_SIZE + (idx as u64) * RKAF_PART_ENTRY_SIZE)
            .ok_or_else(|| CkError::invalid_format("rkaf", "entry offset overflow"))?;
        let mut entry = [0u8; RKAF_PART_ENTRY_SIZE as usize];
        read_exact_at(file, entry_off, &mut entry)?;

        let name = cstr_from_bytes(&entry[0..32]);
        let filename = cstr_from_bytes(&entry[32..92]);
        let nand_size = read_u32_le(&entry, 92);
        let pos = read_u32_le(&entry, 96) as u64;
        let nand_addr = read_u32_le(&entry, 100);
        let padded_size = read_u32_le(&entry, 104) as u64;
        let file_size = read_u32_le(&entry, 108) as u64;

        if filename.eq_ignore_ascii_case("SELF")
            || filename.eq_ignore_ascii_case("RESERVED")
            || (pos == 0 && file_size == 0)
        {
            continue;
        }

        let rel_path = if !filename.is_empty() {
            filename.clone()
        } else if !name.is_empty() {
            name.clone()
        } else {
            format!("rkaf_part_{idx}.bin")
        };

        let dest = sanitize_rel_path(out_dir, &rel_path)?;
        if dest == out_dir {
            return Err(CkError::InvalidPath(PathBuf::from(&rel_path)));
        }

        let rel_end = pos
            .checked_add(file_size)
            .ok_or_else(|| CkError::invalid_format("rkaf", "partition payload offset overflow"))?;
        if rel_end > slice_len {
            return Err(CkError::invalid_format(
                "rkaf",
                format!(
                    "RKAF entry '{rel_path}' ({pos}..{rel_end}) exceeds image bounds ({slice_len})"
                ),
            ));
        }

        let abs_pos = base_offset
            .checked_add(pos)
            .ok_or_else(|| CkError::invalid_format("rkaf", "absolute payload offset overflow"))?;

        // Official afptool wraps `parameter` with an 8-byte `PARM` + u32_le length header and 4-byte CRC.
        let (copy_offset, copy_len) = if name.eq_ignore_ascii_case("parameter") && file_size >= 12 {
            let mut parm_hdr = [0u8; 8];
            read_exact_at(file, abs_pos, &mut parm_hdr)?;
            if &parm_hdr[0..4] == RKAF_PARM_MAGIC {
                let parm_len = read_u32_le(&parm_hdr, 4) as u64;
                if parm_len.checked_add(8).is_some_and(|e| e <= file_size) {
                    (abs_pos + 8, parm_len)
                } else {
                    (abs_pos, file_size)
                }
            } else {
                (abs_pos, file_size)
            }
        } else {
            (abs_pos, file_size)
        };

        ensure_parent_dir(&dest)?;
        sink.progress(
            Some(((idx + 1) as f32 / num_parts.max(1) as f32) * 100.0),
            &format!(
                "Extracting RKAF entry {rel_path} ({copy_len} bytes, nand_addr=0x{nand_addr:08X}, nand_size={nand_size}, padded={padded_size})"
            ),
        );

        file.seek(SeekFrom::Start(copy_offset))?;
        let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(&dest)?);
        copy_exact_stream(file, &mut out, copy_len, sink)?;
        out.flush()?;
        extracted.push(dest);
    }

    if depth == 0 {
        sink.progress(Some(100.0), "Rockchip RKAF extraction complete");
    }
    Ok(extracted)
}

/// Packs `(part_name, rel_filename, src_path)` tuples into a Rockchip `RKAF` update image
/// with a standard 32-byte lowercase ASCII hex MD5 footer. Returns the total written byte count.
pub fn pack_rkaf(
    package_file_entries: &[(String, String, PathBuf)],
    out_img: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<u64> {
    sink.check_canceled()?;
    if package_file_entries.is_empty() {
        return Err(CkError::invalid_format(
            "rkaf",
            "cannot pack RKAF image with zero entries",
        ));
    }
    if package_file_entries.len() > RKAF_MAX_PARTS {
        return Err(CkError::invalid_format(
            "rkaf",
            format!(
                "too many RKAF entries ({} > max {RKAF_MAX_PARTS})",
                package_file_entries.len()
            ),
        ));
    }

    struct PlannedRkafEntry<'a> {
        part_name: &'a str,
        rel_filename: String,
        src_path: &'a Path,
        pos: u64,
        file_size: u64,
        padded_size: u64,
        nand_size: u32,
        nand_addr: u32,
    }

    let raw_header_len =
        RKAF_HEADER_PREFIX_SIZE + (package_file_entries.len() as u64) * RKAF_PART_ENTRY_SIZE;
    let header_padded_len = align_up(raw_header_len, RKAF_ALIGN).max(RKAF_ALIGN);

    let mut cur_pos = header_padded_len;
    let mut planned = Vec::with_capacity(package_file_entries.len());

    for (part_name, rel_filename, src_path) in package_file_entries {
        sink.check_canceled()?;
        let norm_rel = rel_filename.replace('\\', "/");
        if part_name.len() > 32 {
            return Err(CkError::invalid_format(
                "rkaf",
                format!("RKAF partition name '{part_name}' exceeds 32 bytes"),
            ));
        }
        if norm_rel.is_empty() || norm_rel.len() > 60 {
            return Err(CkError::invalid_format(
                "rkaf",
                format!("RKAF entry filename '{norm_rel}' must be 1..=60 bytes"),
            ));
        }
        if !src_path.is_file() {
            return Err(CkError::NotFound(format!(
                "RKAF source file not found: {}",
                src_path.display()
            )));
        }

        let file_size = fs::metadata(src_path)?.len();
        let padded_size = if file_size == 0 {
            0
        } else {
            align_up(file_size, RKAF_ALIGN)
        };

        if u32::try_from(cur_pos).is_err()
            || u32::try_from(file_size).is_err()
            || u32::try_from(padded_size).is_err()
        {
            return Err(CkError::invalid_format(
                "rkaf",
                format!("RKAF entry '{norm_rel}' exceeds 32-bit RKAF size/offset limits"),
            ));
        }

        let nand_size = if padded_size == 0 {
            u32::MAX
        } else {
            (padded_size / 512) as u32
        };

        planned.push(PlannedRkafEntry {
            part_name: part_name.as_str(),
            rel_filename: norm_rel,
            src_path: src_path.as_path(),
            pos: cur_pos,
            file_size,
            padded_size,
            nand_size,
            nand_addr: u32::MAX,
        });

        cur_pos = cur_pos
            .checked_add(padded_size)
            .ok_or_else(|| CkError::invalid_format("rkaf", "RKAF total image size overflow"))?;
    }

    let rkaf_data_len = u32::try_from(cur_pos).map_err(|_| {
        CkError::invalid_format("rkaf", "RKAF total image length exceeds 32-bit limit")
    })?;

    let mut header = vec![0u8; header_padded_len as usize];
    header[0..4].copy_from_slice(RKAF_MAGIC);
    header[4..8].copy_from_slice(&rkaf_data_len.to_le_bytes());
    let model = b"CervineKitchen";
    header[8..8 + model.len()].copy_from_slice(model);
    let manufacturer = b"Rockchip";
    header[72..72 + manufacturer.len()].copy_from_slice(manufacturer);
    header[128..132].copy_from_slice(&0u32.to_le_bytes());
    header[132..136].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    header[136..140].copy_from_slice(&(planned.len() as u32).to_le_bytes());

    for (idx, item) in planned.iter().enumerate() {
        let off = (RKAF_HEADER_PREFIX_SIZE as usize) + idx * (RKAF_PART_ENTRY_SIZE as usize);
        let nb = item.part_name.as_bytes();
        header[off..off + nb.len()].copy_from_slice(nb);
        let fb = item.rel_filename.as_bytes();
        header[off + 32..off + 32 + fb.len()].copy_from_slice(fb);
        header[off + 92..off + 96].copy_from_slice(&item.nand_size.to_le_bytes());
        header[off + 96..off + 100].copy_from_slice(&(item.pos as u32).to_le_bytes());
        header[off + 100..off + 104].copy_from_slice(&item.nand_addr.to_le_bytes());
        header[off + 104..off + 108].copy_from_slice(&(item.padded_size as u32).to_le_bytes());
        header[off + 108..off + 112].copy_from_slice(&(item.file_size as u32).to_le_bytes());
    }

    ensure_parent_dir(out_img)?;
    let mut out = BufWriter::with_capacity(COPY_BUF_SIZE, File::create(out_img)?);
    let mut hasher = Md5::new();

    out.write_all(&header)?;
    hasher.update(&header);

    let zeros = [0u8; RKAF_ALIGN as usize];
    let mut copy_buf = vec![0u8; COPY_BUF_SIZE];
    let total = planned.len();

    for (idx, item) in planned.iter().enumerate() {
        sink.check_canceled()?;
        sink.progress(
            Some(((idx as f32) / total.max(1) as f32) * 95.0),
            &format!(
                "Packing RKAF entry {} ({} bytes)",
                item.rel_filename, item.file_size
            ),
        );

        let mut src_file = File::open(item.src_path)?;
        let mut remaining = item.file_size;
        while remaining > 0 {
            sink.check_canceled()?;
            let to_read = (remaining as usize).min(copy_buf.len());
            let n = src_file.read(&mut copy_buf[..to_read])?;
            if n == 0 {
                return Err(CkError::invalid_format(
                    "rkaf",
                    format!("unexpected EOF while reading {}", item.src_path.display()),
                ));
            }
            out.write_all(&copy_buf[..n])?;
            hasher.update(&copy_buf[..n]);
            remaining -= n as u64;
        }

        let pad_len = (item.padded_size - item.file_size) as usize;
        if pad_len > 0 {
            out.write_all(&zeros[..pad_len])?;
            hasher.update(&zeros[..pad_len]);
        }
    }

    let digest = hasher.finalize();
    let mut md5_hex = String::with_capacity(RKAF_MD5_FOOTER_LEN as usize);
    for byte in digest {
        let _ = write!(&mut md5_hex, "{byte:02x}");
    }
    out.write_all(md5_hex.as_bytes())?;
    out.flush()?;

    let total_written = cur_pos + RKAF_MD5_FOOTER_LEN;
    sink.progress(Some(100.0), "Rockchip RKAF packing complete");
    Ok(total_written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ck_common::NoopSink;
    use tempfile::tempdir;

    fn build_synthetic_update_app(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = vec![0u8; 92]; // standard 92-byte leading zero block
        for (name, payload) in entries {
            out.extend_from_slice(&UPDATE_APP_MAGIC);
            let header_size = 98u32;
            out.extend_from_slice(&header_size.to_le_bytes());
            out.extend_from_slice(&[0u8; 16]); // hw_id / seq
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&[0u8; 32]); // date + time
            let mut name_buf = [0u8; 16];
            let nb = name.as_bytes();
            let n = nb.len().min(16);
            name_buf[..n].copy_from_slice(&nb[..n]);
            out.extend_from_slice(&name_buf);
            out.extend_from_slice(&[0u8; 22]); // crc + blocksize + reserved
            out.extend_from_slice(payload);
            let rem = out.len() % 4;
            if rem != 0 {
                out.extend(std::iter::repeat_n(0u8, 4 - rem));
            }
        }
        out
    }

    #[test]
    fn update_app_list_and_extract() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("UPDATE.APP");
        let data = build_synthetic_update_app(&[
            ("BOOT", b"boot-image-data"),
            ("SYSTEM", b"system-partition-bytes-12345"),
            ("BOOT", b"second-boot"),
        ]);
        fs::write(&src, data).unwrap();

        let listed = list_update_app(&src).unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0], ("boot".to_string(), 15));
        assert_eq!(listed[1], ("system".to_string(), 28));

        let out_dir = dir.path().join("out");
        let extracted = extract_update_app(&src, &out_dir, None, &NoopSink::new()).unwrap();
        assert_eq!(extracted.len(), 3);
        assert_eq!(
            fs::read(out_dir.join("boot.img")).unwrap(),
            b"boot-image-data"
        );
        assert_eq!(
            fs::read(out_dir.join("boot_2.img")).unwrap(),
            b"second-boot"
        );
        assert_eq!(
            fs::read(out_dir.join("system.img")).unwrap(),
            b"system-partition-bytes-12345"
        );

        let filtered_dir = dir.path().join("filtered");
        let only_sys = extract_update_app(
            &src,
            &filtered_dir,
            Some(&["system".to_string()]),
            &NoopSink::new(),
        )
        .unwrap();
        assert_eq!(only_sys.len(), 1);
        assert!(filtered_dir.join("system.img").is_file());
    }

    fn build_synthetic_romfs() -> Vec<u8> {
        let mut img = Vec::new();
        // Header: magic (8) + full_size (4, patch later) + checksum (4) + vol_name ("test\0" padded to 16)
        img.extend_from_slice(ROMFS_MAGIC);
        img.extend_from_slice(&0u32.to_be_bytes());
        img.extend_from_slice(&0u32.to_be_bytes());
        let mut vol = [0u8; 16];
        vol[..4].copy_from_slice(b"test");
        img.extend_from_slice(&vol);
        assert_eq!(img.len(), 32);

        // Entry 1 at offset 32: file "hello.txt" (size 11), next -> 80
        // Header (16) + name "hello.txt\0" padded (16) + data "hello romfs" padded (16) = 48 -> next = 80
        let entry1_off = 32u32;
        let entry2_off = 80u32;
        let sub_entry_off = 112u32;

        // Entry 1: regular file (type 2)
        img.extend_from_slice(&(entry2_off | 2).to_be_bytes());
        img.extend_from_slice(&0u32.to_be_bytes()); // spec_info
        img.extend_from_slice(&11u32.to_be_bytes()); // size
        img.extend_from_slice(&0u32.to_be_bytes()); // checksum
        let mut name1 = [0u8; 16];
        name1[..9].copy_from_slice(b"hello.txt");
        img.extend_from_slice(&name1);
        let mut data1 = [0u8; 16];
        data1[..11].copy_from_slice(b"hello romfs");
        img.extend_from_slice(&data1);
        assert_eq!(img.len(), entry2_off as usize);

        // Entry 2 at offset 80: dir "sub" (type 1), next = 0, spec_info = sub_entry_off (112)
        // Header (16) + name "sub\0" padded (16) = 32 -> end at 112
        img.extend_from_slice(&1u32.to_be_bytes());
        img.extend_from_slice(&sub_entry_off.to_be_bytes());
        img.extend_from_slice(&0u32.to_be_bytes());
        img.extend_from_slice(&0u32.to_be_bytes());
        let mut name2 = [0u8; 16];
        name2[..3].copy_from_slice(b"sub");
        img.extend_from_slice(&name2);
        assert_eq!(img.len(), sub_entry_off as usize);

        // Entry 3 at offset 112: file "a.bin" inside "sub" (type 2), next = 0
        img.extend_from_slice(&2u32.to_be_bytes());
        img.extend_from_slice(&0u32.to_be_bytes());
        img.extend_from_slice(&4u32.to_be_bytes());
        img.extend_from_slice(&0u32.to_be_bytes());
        let mut name3 = [0u8; 16];
        name3[..5].copy_from_slice(b"a.bin");
        img.extend_from_slice(&name3);
        let mut data3 = [0u8; 16];
        data3[..4].copy_from_slice(&[1, 2, 3, 4]);
        img.extend_from_slice(&data3);

        let _ = entry1_off;
        let full_sz = img.len() as u32;
        img[8..12].copy_from_slice(&full_sz.to_be_bytes());
        img
    }

    #[test]
    fn romfs_rejects_out_of_bounds_lengths_and_short_padded_strings() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bad.romfs");
        let mut img = build_synthetic_romfs();
        for size in [
            0u32,
            1,
            15,
            16,
            17,
            31,
            32,
            47,
            49,
            img.len() as u32 + 1,
            u32::MAX,
        ] {
            img[8..12].copy_from_slice(&size.to_be_bytes());
            fs::write(&path, &img).unwrap();
            assert!(
                matches!(
                    extract_romfs(&path, &dir.path().join("out"), &NoopSink::new()),
                    Err(CkError::InvalidFormat { .. })
                ),
                "size={size}"
            );
        }
    }

    #[test]
    fn romfs_extract_nested() {
        let dir = tempdir().unwrap();
        let img_path = dir.path().join("test.romfs");
        fs::write(&img_path, build_synthetic_romfs()).unwrap();

        let out_dir = dir.path().join("out");
        let count = extract_romfs(&img_path, &out_dir, &NoopSink::new()).unwrap();
        assert_eq!(count, 2);
        assert_eq!(fs::read(out_dir.join("hello.txt")).unwrap(), b"hello romfs");
        assert_eq!(
            fs::read(out_dir.join("sub").join("a.bin")).unwrap(),
            vec![1, 2, 3, 4]
        );
    }

    #[test]
    fn rsce_pack_unpack_roundtrip() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("logo.bmp"), b"BM_LOGO_DATA").unwrap();
        fs::write(
            src_dir.join("rk-kernel.dtb"),
            vec![0xD0, 0x0D, 0xFE, 0xED, 0x11],
        )
        .unwrap();

        let order_file = dir.path().join("order.txt");
        fs::write(&order_file, "rk-kernel.dtb\nlogo.bmp\n").unwrap();

        let rsce_img = dir.path().join("resource.img");
        repack_rsce(&src_dir, &order_file, &rsce_img).unwrap();

        let out_dir = dir.path().join("unpacked");
        let names = unpack_rsce(&rsce_img, &out_dir).unwrap();
        assert_eq!(
            names,
            vec!["rk-kernel.dtb".to_string(), "logo.bmp".to_string()]
        );
        assert_eq!(fs::read(out_dir.join("logo.bmp")).unwrap(), b"BM_LOGO_DATA");
        assert_eq!(
            fs::read(out_dir.join("rk-kernel.dtb")).unwrap(),
            vec![0xD0, 0x0D, 0xFE, 0xED, 0x11]
        );
    }

    #[test]
    fn mpk_pack_inspect_extract_roundtrip() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("my_plugin");
        fs::create_dir_all(src_dir.join("scripts")).unwrap();
        fs::write(src_dir.join("info"), b"[module]\nidentifier=demo\n").unwrap();
        fs::write(
            src_dir.join("scripts").join("run.sh"),
            b"#!/bin/sh\necho hi\n",
        )
        .unwrap();

        let mpk_path = dir.path().join("demo.mpk");
        let count = pack_mpk(&src_dir, &mpk_path).unwrap();
        assert_eq!(count, 2);

        let entries = inspect_mpk(&mpk_path).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "info");
        assert_eq!(entries[1].path, "scripts/run.sh");
        assert_eq!(
            entries[0].compressed_size,
            Some(entries[1].offset - entries[0].offset)
        );
        assert_eq!(
            entries[1].compressed_size,
            Some(fs::metadata(&mpk_path).unwrap().len() - entries[1].offset)
        );

        let out_dir = dir.path().join("extracted");
        let extracted = extract_mpk(&mpk_path, &out_dir).unwrap();
        assert_eq!(extracted.len(), 2);
        assert_eq!(
            fs::read(out_dir.join("info")).unwrap(),
            b"[module]\nidentifier=demo\n"
        );
        assert_eq!(
            fs::read(out_dir.join("scripts").join("run.sh")).unwrap(),
            b"#!/bin/sh\necho hi\n"
        );
    }

    #[test]
    fn legacy_mpk_reports_zip_compressed_size() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("legacy.mpk");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        writer
            .start_file(
                "data",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(&[1; 4096]).unwrap();
        writer.finish().unwrap();
        let entries = inspect_mpk(&path).unwrap();
        assert_eq!(entries[0].size, 4096);
        let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        assert_eq!(
            entries[0].compressed_size,
            Some(zip.by_index(0).unwrap().compressed_size())
        );
        assert!(entries[0].compressed_size.unwrap() < 4096);
    }

    #[test]
    fn canceled_trim_discards_partially_copied_temp() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        let input = vec![1; COPY_BUF_SIZE + 1];
        fs::write(&src, &input).unwrap();
        fs::write(&dst, b"before").unwrap();
        let sink = RecordingSink::new(Some(5));
        assert!(matches!(
            trim_raw_image(&src, Some(&dst), 1, &sink),
            Err(CkError::Canceled)
        ));
        assert_eq!(fs::read(src).unwrap(), input);
        assert_eq!(fs::read(dst).unwrap(), b"before");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn trim_raw_image_keeps_data_through_alias_and_cleans_failed_output() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("raw.img");
        fs::write(&src, b"data\0\0").unwrap();
        let alias = dir.path().join("./raw.img");
        assert_eq!(
            trim_raw_image(&src, Some(&alias), 1, &NoopSink::new()).unwrap(),
            (6, 4)
        );
        assert_eq!(fs::read(&src).unwrap(), b"data");
        let target = dir.path().join("dir");
        fs::create_dir(&target).unwrap();
        assert!(trim_raw_image(&src, Some(&target), 1, &NoopSink::new()).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        assert_eq!(fs::read(&src).unwrap(), b"data");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn trim_proc_fd_alias_preserves_source_data() {
        use std::os::fd::AsRawFd;
        let dir = tempdir().unwrap();
        let src = dir.path().join("raw.img");
        fs::write(&src, b"data\0\0").unwrap();
        let file = File::open(&src).unwrap();
        let alias = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        trim_raw_image(&alias, Some(&src), 1, &NoopSink::new()).unwrap();
        assert_eq!(fs::read(src).unwrap(), b"data");
    }

    #[test]
    fn trim_raw_image_trims_trailing_zeros_aligned() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("raw.img");
        let mut content = vec![0u8; 32 * 1024];
        content[0..5000].fill(0xAB);
        fs::write(&src, &content).unwrap();

        let dst = dir.path().join("trimmed.img");
        let (old_sz, new_sz) = trim_raw_image(&src, Some(&dst), 4096, &NoopSink::new()).unwrap();
        assert_eq!(old_sz, 32 * 1024);
        assert_eq!(new_sz, 8192);
        assert_eq!(fs::metadata(&dst).unwrap().len(), 8192);
        assert_eq!(fs::metadata(&src).unwrap().len(), 32 * 1024);

        // In-place trim
        let (old2, new2) = trim_raw_image(&src, None, 4096, &NoopSink::new()).unwrap();
        assert_eq!(old2, 32 * 1024);
        assert_eq!(new2, 8192);
        assert_eq!(fs::metadata(&src).unwrap().len(), 8192);
    }

    #[test]
    fn tar_forward_link_chains_require_an_archived_target() {
        for missing in [false, true] {
            let dir = tempdir().unwrap();
            let path = dir.path().join("links.tar");
            let mut builder = tar::Builder::new(Vec::new());
            for (name, target) in [("first", "next"), ("next", "data")] {
                let mut h = tar::Header::new_gnu();
                h.set_size(0);
                h.set_entry_type(tar::EntryType::Link);
                builder.append_link(&mut h, name, target).unwrap();
            }
            if !missing {
                let mut h = tar::Header::new_gnu();
                h.set_size(3);
                builder.append_data(&mut h, "data", &b"abc"[..]).unwrap();
            }
            fs::write(&path, builder.into_inner().unwrap()).unwrap();
            let out = dir.path().join("out");
            fs::create_dir(&out).unwrap();
            fs::write(out.join("data"), b"stale").unwrap();
            let result = extract_tar_safe(&path, &out, &NoopSink::new());
            if missing {
                assert!(matches!(result, Err(CkError::NotFound(_))));
            } else {
                assert_eq!(result.unwrap(), 3);
                assert_eq!(fs::read(out.join("first")).unwrap(), b"abc");
                fs::write(out.join("data"), b"updated").unwrap();
                assert_eq!(fs::read(out.join("next")).unwrap(), b"updated");
            }
        }
    }

    #[test]
    fn extract_tar_safe_rejects_path_traversal() {
        let dir = tempdir().unwrap();
        let tar_path = dir.path().join("evil.tar");

        // Manually craft a TAR header with `../escape.txt` because tar::Builder blocks `..`
        let mut header = [0u8; 512];
        let evil_name = b"../escape.txt";
        header[..evil_name.len()].copy_from_slice(evil_name);
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(b"00000000005\0");
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0'; // regular file
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let cksum: u32 = header.iter().map(|&b| b as u32).sum();
        let cksum_str = format!("{cksum:06o}\0 ");
        header[148..156].copy_from_slice(cksum_str.as_bytes());

        let mut tar_bytes = Vec::new();
        tar_bytes.extend_from_slice(&header);
        let mut payload = [0u8; 512];
        payload[..5].copy_from_slice(b"pwned");
        tar_bytes.extend_from_slice(&payload);
        tar_bytes.extend_from_slice(&[0u8; 1024]);
        fs::write(&tar_path, tar_bytes).unwrap();

        let out_dir = dir.path().join("out");
        let res = extract_tar_safe(&tar_path, &out_dir, &NoopSink::new());
        assert!(matches!(res, Err(CkError::InvalidPath(_))));
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn extract_tar_safe_supports_gzip_and_zstd() {
        let dir = tempdir().unwrap();

        // Build plain tar bytes
        let mut tar_buf = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_buf);
            let mut hdr = tar::Header::new_gnu();
            let content = b"safe tar payload";
            hdr.set_size(content.len() as u64);
            hdr.set_mode(0o644);
            hdr.set_cksum();
            builder
                .append_data(&mut hdr, "dir/hello.txt", &content[..])
                .unwrap();
            builder.finish().unwrap();
        }

        // Write .tar.zst
        let zst_path = dir.path().join("archive.tar.zst");
        {
            let f = File::create(&zst_path).unwrap();
            let mut enc = zstd::stream::Encoder::new(f, 3).unwrap();
            enc.write_all(&tar_buf).unwrap();
            enc.finish().unwrap();
        }

        let out_dir = dir.path().join("out_zst");
        let n = extract_tar_safe(&zst_path, &out_dir, &NoopSink::new()).unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            fs::read(out_dir.join("dir").join("hello.txt")).unwrap(),
            b"safe tar payload"
        );

        // Write .tar.xz
        let xz_path = dir.path().join("archive.tar.xz");
        {
            let f = File::create(&xz_path).unwrap();
            let mut enc =
                lzma_rust2::XzWriter::new(f, lzma_rust2::XzOptions::with_preset(1)).unwrap();
            enc.write_all(&tar_buf).unwrap();
            enc.finish().unwrap();
        }
        let out_xz = dir.path().join("out_xz");
        assert_eq!(
            extract_tar_safe(&xz_path, &out_xz, &NoopSink::new()).unwrap(),
            1
        );
        assert_eq!(
            fs::read(out_xz.join("dir").join("hello.txt")).unwrap(),
            b"safe tar payload"
        );

        // Write .tar.bz2
        let bz2_path = dir.path().join("archive.tar.bz2");
        {
            let f = File::create(&bz2_path).unwrap();
            let mut enc = bzip2::write::BzEncoder::new(f, bzip2::Compression::fast());
            enc.write_all(&tar_buf).unwrap();
            enc.finish().unwrap();
        }
        let out_bz2 = dir.path().join("out_bz2");
        assert_eq!(
            extract_tar_safe(&bz2_path, &out_bz2, &NoopSink::new()).unwrap(),
            1
        );
        assert_eq!(
            fs::read(out_bz2.join("dir").join("hello.txt")).unwrap(),
            b"safe tar payload"
        );
    }

    struct RecordingSink {
        percents: Mutex<Vec<f32>>,
        messages: Mutex<Vec<String>>,
        cancel_after_checks: Option<usize>,
        checks: std::sync::atomic::AtomicUsize,
        token: ck_common::CancelToken,
    }

    impl RecordingSink {
        fn new(cancel_after_checks: Option<usize>) -> Self {
            Self {
                percents: Mutex::new(Vec::new()),
                messages: Mutex::new(Vec::new()),
                cancel_after_checks,
                checks: std::sync::atomic::AtomicUsize::new(0),
                token: ck_common::CancelToken::new(),
            }
        }
    }

    impl ProgressSink for RecordingSink {
        fn log(&self, _level: ck_common::LogLevel, _message: &str) {}

        fn progress(&self, percent: Option<f32>, message: &str) {
            if let Some(p) = percent {
                self.percents.lock().unwrap().push(p);
            }
            self.messages.lock().unwrap().push(message.to_string());
        }

        fn cancel_token(&self) -> &ck_common::CancelToken {
            &self.token
        }

        fn check_canceled(&self) -> CkResult<()> {
            let n = self.checks.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(limit) = self.cancel_after_checks {
                if n >= limit {
                    self.token.cancel();
                }
            }
            self.token.check()
        }
    }

    #[test]
    fn extract_tar_safe_emits_monotonic_progress_and_handles_cancel() {
        let dir = tempdir().unwrap();

        // Generate pseudo-random incompressible payload so the compressed .tar.gz spans
        // multiple 64 KiB read chunks and emits smooth intermediate progress ticks.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut payload = vec![0u8; 512 * 1024];
        for b in &mut payload {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *b = (state & 0xFF) as u8;
        }

        let mut tar_buf = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_buf);
            for name in ["images/part_a.img", "images/part_b.img"] {
                let mut hdr = tar::Header::new_gnu();
                hdr.set_size(payload.len() as u64);
                hdr.set_mode(0o644);
                hdr.set_cksum();
                builder.append_data(&mut hdr, name, &payload[..]).unwrap();
            }
            builder.finish().unwrap();
        }

        let tgz_path = dir.path().join("fastboot.tar.gz");
        {
            let f = File::create(&tgz_path).unwrap();
            let mut enc = flate2::write::GzEncoder::new(f, Compression::fast());
            enc.write_all(&tar_buf).unwrap();
            enc.finish().unwrap();
        }

        // 1. Full extraction emits monotonic progress reaching 100.0%
        let out_ok = dir.path().join("out_ok");
        let rec_sink = RecordingSink::new(None);
        let count = extract_tar_safe(&tgz_path, &out_ok, &rec_sink).unwrap();
        assert_eq!(count, 2);
        assert_eq!(fs::read(out_ok.join("images/part_a.img")).unwrap(), payload);
        assert_eq!(fs::read(out_ok.join("images/part_b.img")).unwrap(), payload);

        let pcts = rec_sink.percents.lock().unwrap().clone();
        assert!(
            pcts.len() >= 3,
            "expected multiple streaming progress ticks, got {pcts:?}"
        );
        for pair in pcts.windows(2) {
            assert!(
                pair[1] >= pair[0],
                "progress must be monotonic non-decreasing: {pcts:?}"
            );
        }
        assert!(
            (pcts.last().copied().unwrap_or_default() - 100.0).abs() < 0.01,
            "final progress must reach 100.0%, got {pcts:?}"
        );
        assert_eq!(
            rec_sink.messages.lock().unwrap().last().map(String::as_str),
            Some("TAR extraction complete")
        );

        // 2. Mid-decompression cancellation returns CkError::Canceled cleanly
        let out_cancel = dir.path().join("out_cancel");
        let cancel_sink = RecordingSink::new(Some(4));
        let err = extract_tar_safe(&tgz_path, &out_cancel, &cancel_sink).unwrap_err();
        assert!(
            matches!(err, CkError::Canceled),
            "expected CkError::Canceled, got {err:?}"
        );
    }

    #[test]
    fn same_dir_merge_stages_before_replacing_and_zero_fill_overwrites() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let xml = root.join("rawprogram.xml");
        let out = root.join("system.img");
        let part = root.join("fill.img");
        fs::write(&out, b"abcdefgh1234").unwrap();
        fs::write(&xml,r#"<program filename="system.img" label="system" start_sector="0" SECTOR_SIZE_IN_BYTES="4"/>
            <program filename="fill.img" label="system" start_sector="1" SECTOR_SIZE_IN_BYTES="4"/>"#).unwrap();
        let mut sparse = ANDROID_SPARSE_MAGIC.to_le_bytes().to_vec();
        fs::write(&part, &sparse).unwrap();
        assert!(merge_qcom_rawprogram(&xml, root, root, &NoopSink::new()).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"abcdefgh1234");
        assert_eq!(fs::read_dir(root).unwrap().count(), 3);
        for value in [1u16, 0, 28, 12] {
            sparse.extend(value.to_le_bytes());
        }
        for value in [4u32, 2, 2, 0] {
            sparse.extend(value.to_le_bytes());
        }
        for value in [
            SPARSE_CHUNK_FILL as u32,
            1,
            16,
            0,
            SPARSE_CHUNK_DONT_CARE as u32,
            1,
            12,
        ] {
            sparse.extend(value.to_le_bytes());
        }
        fs::write(&part, &sparse).unwrap();
        let sink = RecordingSink::new(Some(8));
        assert!(matches!(
            merge_qcom_rawprogram(&xml, root, root, &sink),
            Err(CkError::Canceled)
        ));
        assert_eq!(fs::read(&out).unwrap(), b"abcdefgh1234");
        assert_eq!(fs::read_dir(root).unwrap().count(), 3);
        merge_qcom_rawprogram(&xml, root, root, &NoopSink::new()).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"abcd\0\0\0\x001234");
        assert_eq!(fs::read_dir(root).unwrap().count(), 3);
    }

    #[test]
    fn rawprogram_checks_other_groups_before_publishing() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let xml = root.join("rawprogram.xml");
        fs::write(root.join("a.img"), b"before").unwrap();
        fs::write(root.join("x"), b"part").unwrap();
        fs::write(
            &xml,
            r#"<program filename="x" label="a" start_sector="0"/>
          <program filename="x" label="a" start_sector="1"/>
          <program filename="a.img" label="b" start_sector="0"/>
          <program filename="x" label="b" start_sector="1"/>"#,
        )
        .unwrap();
        assert!(merge_qcom_rawprogram(&xml, root, root, &NoopSink::new()).is_err());
        assert_eq!(fs::read(root.join("a.img")).unwrap(), b"before");
        assert!(!root.join("b.img").exists());
    }

    #[test]
    fn merge_qcom_rawprogram_merges_multipart_raw() {
        let dir = tempdir().unwrap();
        let img_dir = dir.path().join("imgs");
        fs::create_dir_all(&img_dir).unwrap();
        fs::write(img_dir.join("system_1.img"), vec![0x11u8; 4096]).unwrap();
        fs::write(img_dir.join("system_2.img"), vec![0x22u8; 4096]).unwrap();

        let xml_path = dir.path().join("rawprogram0.xml");
        fs::write(
            &xml_path,
            r#"<?xml version="1.0" ?>
<data>
  <program SECTOR_SIZE_IN_BYTES="4096" file_sector_offset="0" filename="system_1.img" label="system" num_partition_sectors="1" start_sector="100" />
  <program SECTOR_SIZE_IN_BYTES="4096" file_sector_offset="0" filename="system_2.img" label="system" num_partition_sectors="1" start_sector="102" />
</data>"#,
        )
        .unwrap();

        let out_dir = dir.path().join("merged");
        let merged =
            merge_qcom_rawprogram(&xml_path, &img_dir, &out_dir, &NoopSink::new()).unwrap();
        assert_eq!(merged.len(), 1);
        let bytes = fs::read(&merged[0]).unwrap();
        assert_eq!(bytes.len(), 3 * 4096);
        assert_eq!(&bytes[0..4096], &vec![0x11u8; 4096][..]);
        assert_eq!(&bytes[4096..8192], &vec![0x00u8; 4096][..]);
        assert_eq!(&bytes[8192..12288], &vec![0x22u8; 4096][..]);
    }

    #[test]
    fn pac_uses_both_high_words_and_checks_bounds() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("high.pac");
        let mut buf = vec![0u8; PAC_HEADER_SIZE as usize + PAC_FILE_STRUCT_SIZE as usize];
        buf[1076] = 1;
        buf[1080..1084].copy_from_slice(&(PAC_HEADER_SIZE as u32).to_le_bytes());
        buf[PAC_MAGIC_OFFSET..PAC_MAGIC_OFFSET + 4].copy_from_slice(&PAC_MAGIC.to_le_bytes());
        let entry = &mut buf[PAC_HEADER_SIZE as usize..];
        entry[0..4].copy_from_slice(&PAC_FILE_STRUCT_SIZE.to_le_bytes());
        entry[516] = b'x';
        entry[1532] = 2;
        entry[1536] = 1;
        entry[1540] = 3;
        entry[1552] = 7;
        assert_eq!(pac_payload_range(entry), ((1 << 32) + 7, (2 << 32) + 3));
        let out = dir.path().join("out");
        for (hi_size, hi_off) in [(1, 0), (0, 1)] {
            buf[PAC_HEADER_SIZE as usize + 1532] = hi_size;
            buf[PAC_HEADER_SIZE as usize + 1536] = hi_off;
            fs::write(&path, &buf).unwrap();
            assert!(matches!(
                extract_pac(&path, &out, &NoopSink::new()),
                Err(CkError::InvalidFormat { .. })
            ));
        }
        #[cfg(unix)]
        {
            let mut f = OpenOptions::new().write(true).open(&path).unwrap();
            f.seek(SeekFrom::Start((1 << 32) + 7)).unwrap();
            f.write_all(b"abc").unwrap();
            extract_pac(&path, &out, &NoopSink::new()).unwrap();
            assert_eq!(fs::read(out.join("x")).unwrap(), b"abc");
        }
    }

    #[test]
    fn pac_kdz_dz_nb0_allwinner_amlogic_synthetic_extract() {
        let dir = tempdir().unwrap();
        let sink = NoopSink::new();

        // 1. PAC
        {
            let payload = b"unisoc-boot-img";
            let data_off = (PAC_HEADER_SIZE + PAC_FILE_STRUCT_SIZE as u64) as u32;
            let mut pac = vec![0u8; PAC_HEADER_SIZE as usize];
            pac[1076..1080].copy_from_slice(&1u32.to_le_bytes()); // file_count = 1
            pac[1080..1084].copy_from_slice(&(PAC_HEADER_SIZE as u32).to_le_bytes()); // dir_offset
            pac[PAC_MAGIC_OFFSET..PAC_MAGIC_OFFSET + 4].copy_from_slice(&PAC_MAGIC.to_le_bytes());

            let mut entry = vec![0u8; PAC_FILE_STRUCT_SIZE as usize];
            entry[0..4].copy_from_slice(&PAC_FILE_STRUCT_SIZE.to_le_bytes());
            let name_u16: Vec<u16> = "boot.img".encode_utf16().collect();
            for (i, u) in name_u16.iter().enumerate() {
                entry[516 + i * 2..516 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            entry[1540..1544].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            entry[1552..1556].copy_from_slice(&data_off.to_le_bytes());
            pac.extend_from_slice(&entry);
            pac.extend_from_slice(payload);

            let pac_path = dir.path().join("test.pac");
            fs::write(&pac_path, pac).unwrap();
            let out = dir.path().join("pac_out");
            let res = extract_pac(&pac_path, &out, &sink).unwrap();
            assert_eq!(res.len(), 1);
            assert_eq!(fs::read(out.join("boot.img")).unwrap(), payload);
        }

        // 2. KDZ
        {
            let payload = b"fake-dz-blob";
            let mut kdz = Vec::new();
            kdz.extend_from_slice(&KDZ_MAGICS[2]);
            let mut rec = [0u8; KDZ_ENTRY_SIZE as usize];
            rec[..7].copy_from_slice(b"fw.dz\0\0");
            let data_off = 8 + KDZ_ENTRY_SIZE + 1;
            rec[256..264].copy_from_slice(&(payload.len() as u64).to_le_bytes());
            rec[264..272].copy_from_slice(&data_off.to_le_bytes());
            kdz.extend_from_slice(&rec);
            kdz.push(0x00); // end of headers
            kdz.extend_from_slice(payload);

            let kdz_path = dir.path().join("test.kdz");
            fs::write(&kdz_path, kdz).unwrap();
            let out = dir.path().join("kdz_out");
            let res = extract_kdz(&kdz_path, &out, &sink).unwrap();
            assert_eq!(res.len(), 1);
            assert_eq!(fs::read(out.join("fw.dz")).unwrap(), payload);
        }

        // 3. DZ (both zlib and zstd chunks)
        {
            let mut dz = vec![0u8; DZ_HEADER_LEN as usize];
            dz[0..4].copy_from_slice(&DZ_FILE_MAGIC);

            let raw1 = b"zlib-chunk-payload";
            let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
            zenc.write_all(raw1).unwrap();
            let comp1 = zenc.finish().unwrap();

            let mut ch1 = [0u8; DZ_HEADER_LEN as usize];
            ch1[0..4].copy_from_slice(&DZ_CHUNK_MAGIC);
            ch1[36..46].copy_from_slice(b"boot_a.bin");
            ch1[100..104].copy_from_slice(&(raw1.len() as u32).to_le_bytes());
            ch1[104..108].copy_from_slice(&(comp1.len() as u32).to_le_bytes());
            dz.extend_from_slice(&ch1);
            dz.extend_from_slice(&comp1);

            let raw2 = b"zstd-chunk-payload";
            let comp2 = zstd::stream::encode_all(&raw2[..], 3).unwrap();
            let mut ch2 = [0u8; DZ_HEADER_LEN as usize];
            ch2[0..4].copy_from_slice(&DZ_CHUNK_MAGIC);
            ch2[36..48].copy_from_slice(b"vendor_a.bin");
            ch2[100..104].copy_from_slice(&(raw2.len() as u32).to_le_bytes());
            ch2[104..108].copy_from_slice(&(comp2.len() as u32).to_le_bytes());
            dz.extend_from_slice(&ch2);
            dz.extend_from_slice(&comp2);

            let dz_path = dir.path().join("test.dz");
            fs::write(&dz_path, dz).unwrap();
            let out = dir.path().join("dz_out");
            let res = extract_dz(&dz_path, &out, &sink).unwrap();
            assert_eq!(res.len(), 2);
            assert_eq!(fs::read(out.join("boot_a.bin")).unwrap(), raw1);
            assert_eq!(fs::read(out.join("vendor_a.bin")).unwrap(), raw2);
        }

        // 4. NB0
        {
            let payload = b"nokia-recovery";
            let mut nb0 = Vec::new();
            nb0.extend_from_slice(&1u32.to_le_bytes());
            let mut rec = [0u8; NB0_ENTRY_SIZE as usize];
            rec[0..4].copy_from_slice(&0u32.to_le_bytes()); // rel offset 0
            rec[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            rec[16..28].copy_from_slice(b"recovery.img");
            nb0.extend_from_slice(&rec);
            nb0.extend_from_slice(payload);

            let nb0_path = dir.path().join("test.nb0");
            fs::write(&nb0_path, nb0).unwrap();
            let out = dir.path().join("nb0_out");
            let res = extract_nb0(&nb0_path, &out, &sink).unwrap();
            assert_eq!(res.len(), 1);
            assert_eq!(fs::read(out.join("recovery.img")).unwrap(), payload);
        }

        // 5. Allwinner IMAGEWTY v3
        {
            let payload = b"allwinner-boot";
            let mut aw = vec![0u8; 2048];
            aw[0..8].copy_from_slice(IMAGEWTY_MAGIC);
            aw[8..12].copy_from_slice(&0x0300u32.to_le_bytes()); // v3
            aw[28..32].copy_from_slice(&1024u32.to_le_bytes()); // image_header_size
            aw[60..64].copy_from_slice(&1u32.to_le_bytes()); // num_files = 1

            // File header at 1024
            let fh = &mut aw[1024..2048];
            fh[0x24..0x24 + 8].copy_from_slice(b"boot.fex");
            fh[0x124..0x128].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            fh[0x12C..0x130].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            fh[0x134..0x138].copy_from_slice(&2048u32.to_le_bytes());
            aw.extend_from_slice(payload);

            let aw_path = dir.path().join("aw.img");
            fs::write(&aw_path, aw).unwrap();
            let out = dir.path().join("aw_out");
            let res = extract_allwinner(&aw_path, &out, &sink).unwrap();
            assert_eq!(res.len(), 1);
            assert_eq!(fs::read(out.join("boot.fex")).unwrap(), payload);
        }

        // 6. Amlogic v2
        {
            let payload = b"amlogic-dtb-bytes";
            let data_off = AML_HEADER_SIZE + AML_V2_ITEM_SIZE;
            let mut aml = vec![0u8; AML_HEADER_SIZE as usize];
            aml[4..8].copy_from_slice(&2u32.to_le_bytes()); // version 2
            aml[8..12].copy_from_slice(&AMLOGIC_MAGIC.to_le_bytes());
            aml[24..28].copy_from_slice(&1u32.to_le_bytes()); // itemNum = 1

            let mut item = vec![0u8; AML_V2_ITEM_SIZE as usize];
            item[8..16].copy_from_slice(&data_off.to_le_bytes());
            item[16..24].copy_from_slice(&(payload.len() as u64).to_le_bytes());
            item[24..24 + 9].copy_from_slice(b"PARTITION");
            item[280..280 + 4].copy_from_slice(b"boot");
            aml.extend_from_slice(&item);
            aml.extend_from_slice(payload);

            let aml_path = dir.path().join("aml.img");
            fs::write(&aml_path, aml).unwrap();
            let out = dir.path().join("aml_out");
            let res = extract_amlogic(&aml_path, &out, &sink).unwrap();
            assert_eq!(res.len(), 1);
            assert_eq!(fs::read(out.join("boot.PARTITION")).unwrap(), payload);
            assert!(out.join("config").join("image.cfg").is_file());
        }
    }

    #[test]
    fn rkaf_pack_and_extract_roundtrip() {
        let dir = tempdir().unwrap();
        let sink = NoopSink::new();

        let src_dir = dir.path().join("src");
        fs::create_dir_all(src_dir.join("Image")).unwrap();
        let pkg_file = src_dir.join("package-file");
        let param_file = src_dir.join("parameter.txt");
        let boot_file = src_dir.join("Image").join("boot.img");

        let pkg_bytes =
            b"package-file\tpackage-file\nparameter\tparameter.txt\nboot\tImage/boot.img\n";
        let param_bytes = b"FIRMWARE_VER:14.0\nCMDLINE:mtdparts=rk29xxnand:0x2000@0x4000(boot)\n";
        let boot_bytes = vec![0xA5u8; 3000]; // spans > 1 RKAF alignment block (2048)

        fs::write(&pkg_file, pkg_bytes).unwrap();
        fs::write(&param_file, param_bytes).unwrap();
        fs::write(&boot_file, &boot_bytes).unwrap();

        let entries = vec![
            (
                "package-file".to_string(),
                "package-file".to_string(),
                pkg_file,
            ),
            (
                "parameter".to_string(),
                "parameter.txt".to_string(),
                param_file,
            ),
            ("boot".to_string(), "Image/boot.img".to_string(), boot_file),
        ];

        let rkaf_path = dir.path().join("update.img");
        let written = pack_rkaf(&entries, &rkaf_path, &sink).unwrap();
        let raw = fs::read(&rkaf_path).unwrap();
        assert_eq!(written, raw.len() as u64);
        assert_eq!(&raw[0..4], b"RKAF");

        // Verify 32-byte ASCII hex MD5 footer over payload preceding footer
        let data_len = raw.len() - 32;
        assert_eq!(read_u32_le(&raw, 4) as usize, data_len);
        let expected_md5 = Md5::digest(&raw[..data_len]);
        let mut expected_hex = String::with_capacity(32);
        for b in expected_md5 {
            let _ = write!(&mut expected_hex, "{b:02x}");
        }
        assert_eq!(&raw[data_len..], expected_hex.as_bytes());

        // Extract direct RKAF
        let out_dir = dir.path().join("rkaf_out");
        let extracted = extract_rk_firmware(&rkaf_path, &out_dir, &sink).unwrap();
        assert_eq!(extracted.len(), 3);
        assert_eq!(fs::read(out_dir.join("package-file")).unwrap(), pkg_bytes);
        assert_eq!(
            fs::read(out_dir.join("parameter.txt")).unwrap(),
            param_bytes
        );
        assert_eq!(
            fs::read(out_dir.join("Image").join("boot.img")).unwrap(),
            boot_bytes
        );
    }

    #[test]
    fn rkfw_wrapping_bootloader_and_rkaf_extracts_recursively() {
        let dir = tempdir().unwrap();
        let sink = NoopSink::new();

        // First pack an inner RKAF image
        let src_dir = dir.path().join("inner_src");
        fs::create_dir_all(&src_dir).unwrap();
        let kernel_path = src_dir.join("kernel.img");
        let dtb_path = src_dir.join("resource.img");
        fs::write(&kernel_path, b"rockchip-kernel-image-payload").unwrap();
        fs::write(&dtb_path, b"rockchip-resource-payload-123456").unwrap();

        let inner_rkaf = dir.path().join("inner_update.img");
        pack_rkaf(
            &[
                (
                    "kernel".to_string(),
                    "Image/kernel.img".to_string(),
                    kernel_path,
                ),
                (
                    "resource".to_string(),
                    "Image/resource.img".to_string(),
                    dtb_path,
                ),
            ],
            &inner_rkaf,
            &sink,
        )
        .unwrap();
        let rkaf_bytes = fs::read(&inner_rkaf).unwrap();

        // Build an RKFW wrapper containing header (102 bytes) + bootloader + RKAF + 32-byte MD5
        let loader_bytes = b"RK3588_MINILOADER_BINARY_PAYLOAD";
        let loader_off = 102u32;
        let loader_sz = loader_bytes.len() as u32;
        let image_off = loader_off + loader_sz;
        let image_sz = rkaf_bytes.len() as u32;

        let mut rkfw = vec![0u8; 102];
        rkfw[0..4].copy_from_slice(b"RKFW");
        rkfw[4..6].copy_from_slice(&102u16.to_le_bytes());
        rkfw[25..29].copy_from_slice(&loader_off.to_le_bytes());
        rkfw[29..33].copy_from_slice(&loader_sz.to_le_bytes());
        rkfw[33..37].copy_from_slice(&image_off.to_le_bytes());
        rkfw[37..41].copy_from_slice(&image_sz.to_le_bytes());
        rkfw.extend_from_slice(loader_bytes);
        rkfw.extend_from_slice(&rkaf_bytes);

        let digest = Md5::digest(&rkfw);
        let mut md5_hex = String::with_capacity(32);
        for b in digest {
            let _ = write!(&mut md5_hex, "{b:02x}");
        }
        rkfw.extend_from_slice(md5_hex.as_bytes());

        let rkfw_path = dir.path().join("full_rkfw.img");
        fs::write(&rkfw_path, rkfw).unwrap();

        let out_dir = dir.path().join("rkfw_out");
        let extracted = extract_rk_firmware(&rkfw_path, &out_dir, &sink).unwrap();
        assert_eq!(extracted.len(), 3);
        assert_eq!(fs::read(out_dir.join("boot.bin")).unwrap(), loader_bytes);
        assert_eq!(
            fs::read(out_dir.join("Image").join("kernel.img")).unwrap(),
            b"rockchip-kernel-image-payload"
        );
        assert_eq!(
            fs::read(out_dir.join("Image").join("resource.img")).unwrap(),
            b"rockchip-resource-payload-123456"
        );
    }

    #[test]
    fn rkaf_extract_strips_parm_header_and_rejects_traversal() {
        let dir = tempdir().unwrap();
        let sink = NoopSink::new();

        // 1. Official PARM-wrapped parameter entry
        let param_text = b"MACHINE_MODEL:RK3588\n";
        let mut parm_blob = Vec::new();
        parm_blob.extend_from_slice(b"PARM");
        parm_blob.extend_from_slice(&(param_text.len() as u32).to_le_bytes());
        parm_blob.extend_from_slice(param_text);
        parm_blob.extend_from_slice(&0x1234_5678u32.to_le_bytes()); // CRC trailer

        let parm_src = dir.path().join("parm_raw");
        fs::write(&parm_src, &parm_blob).unwrap();
        let rkaf_parm = dir.path().join("parm.img");
        pack_rkaf(
            &[(
                "parameter".to_string(),
                "parameter.txt".to_string(),
                parm_src,
            )],
            &rkaf_parm,
            &sink,
        )
        .unwrap();

        let parm_out = dir.path().join("parm_out");
        extract_rk_firmware(&rkaf_parm, &parm_out, &sink).unwrap();
        assert_eq!(
            fs::read(parm_out.join("parameter.txt")).unwrap(),
            param_text
        );

        // 2. Path traversal entry must be rejected
        let evil_src = dir.path().join("evil.bin");
        fs::write(&evil_src, b"nope").unwrap();
        let evil_rkaf = dir.path().join("evil.img");
        pack_rkaf(
            &[("evil".to_string(), "../escape.img".to_string(), evil_src)],
            &evil_rkaf,
            &sink,
        )
        .unwrap();

        let evil_out = dir.path().join("evil_out");
        let err = extract_rk_firmware(&evil_rkaf, &evil_out, &sink).unwrap_err();
        assert!(matches!(err, CkError::InvalidPath(_)));
        assert!(!dir.path().join("escape.img").exists());
    }
}
