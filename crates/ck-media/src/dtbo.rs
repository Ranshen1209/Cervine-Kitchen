use ck_common::{write_file_atomic, CkError, CkResult, ProgressSink};
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

pub const DTBO_MAGIC: u32 = 0xD7B7_AB1E;
pub const ACPIO_MAGIC: u32 = 0x4143_5049;

const DT_TABLE_HEADER_SIZE: u32 = 32;
const DT_ENTRY_HEADER_SIZE: u32 = 32;
const COMPRESSION_FORMAT_MASK: u32 = 0x0f;

/// Compression format stored in DTBO v1 entry flags (`flags & 0x0f`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtboCompression {
    #[default]
    None,
    Zlib,
    Gzip,
}

impl DtboCompression {
    pub fn from_flags(flags: u32) -> CkResult<Self> {
        match flags & COMPRESSION_FORMAT_MASK {
            0x00 => Ok(Self::None),
            0x01 => Ok(Self::Zlib),
            0x02 => Ok(Self::Gzip),
            other => Err(CkError::Unsupported(format!(
                "unsupported DTBO compression format 0x{other:x}"
            ))),
        }
    }

    pub fn to_flag_bits(self) -> u32 {
        match self {
            Self::None => 0x00,
            Self::Zlib => 0x01,
            Self::Gzip => 0x02,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Zlib => "zlib",
            Self::Gzip => "gzip",
        }
    }
}

/// Metadata for a single Device Tree Blob entry inside a DTBO image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtboEntryMeta {
    pub dt_size: u32,
    pub dt_offset: u32,
    pub id: u32,
    pub rev: u32,
    pub custom: [u32; 4],
    pub compression: DtboCompression,
}

/// Parsed DTBO table header and entry descriptors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtboInfo {
    pub magic: u32,
    pub total_size: u32,
    pub header_size: u32,
    pub dt_entry_size: u32,
    pub dt_entry_count: u32,
    pub dt_entries_offset: u32,
    pub page_size: u32,
    pub version: u32,
    pub entries: Vec<DtboEntryMeta>,
}

fn read_be_u32(data: &[u8], off: usize, field: &'static str) -> CkResult<u32> {
    let end = off.checked_add(4).ok_or_else(|| {
        CkError::invalid_format("dtbo", format!("offset overflow reading {field}"))
    })?;
    let bytes: [u8; 4] = data
        .get(off..end)
        .ok_or_else(|| {
            CkError::invalid_format(
                "dtbo",
                format!("truncated DTBO reading {field} at offset {off}"),
            )
        })?
        .try_into()
        .map_err(|_| CkError::invalid_format("dtbo", format!("failed reading {field}")))?;
    Ok(u32::from_be_bytes(bytes))
}

fn parse_dtbo_bytes(data: &[u8]) -> CkResult<DtboInfo> {
    if data.len() < DT_TABLE_HEADER_SIZE as usize {
        return Err(CkError::invalid_format(
            "dtbo",
            format!("file too small ({} bytes) for DTBO header", data.len()),
        ));
    }

    let magic = read_be_u32(data, 0, "magic")?;
    if magic != DTBO_MAGIC && magic != ACPIO_MAGIC {
        return Err(CkError::invalid_format(
            "dtbo",
            format!("invalid DTBO magic 0x{magic:08x}"),
        ));
    }

    let total_size = read_be_u32(data, 4, "total_size")?;
    let header_size = read_be_u32(data, 8, "header_size")?;
    let dt_entry_size = read_be_u32(data, 12, "dt_entry_size")?;
    let dt_entry_count = read_be_u32(data, 16, "dt_entry_count")?;
    let dt_entries_offset = read_be_u32(data, 20, "dt_entries_offset")?;
    let page_size = read_be_u32(data, 24, "page_size")?;
    let version = read_be_u32(data, 28, "version")?;

    if header_size < DT_TABLE_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "dtbo",
            format!("invalid header_size {header_size}"),
        ));
    }
    if dt_entry_size < DT_ENTRY_HEADER_SIZE {
        return Err(CkError::invalid_format(
            "dtbo",
            format!("invalid dt_entry_size {dt_entry_size}"),
        ));
    }
    if version > 1 {
        return Err(CkError::Unsupported(format!(
            "unsupported DTBO header version {version}"
        )));
    }

    let entries_start = dt_entries_offset as usize;
    let table_bytes = (dt_entry_count as usize)
        .checked_mul(dt_entry_size as usize)
        .ok_or_else(|| CkError::invalid_format("dtbo", "entry table size overflow"))?;
    let table_end = entries_start
        .checked_add(table_bytes)
        .ok_or_else(|| CkError::invalid_format("dtbo", "entry table offset overflow"))?;
    if table_end > data.len() {
        return Err(CkError::invalid_format(
            "dtbo",
            format!(
                "truncated DTBO entry table: need {table_end} bytes, file has {}",
                data.len()
            ),
        ));
    }

    let mut entries = Vec::with_capacity(dt_entry_count as usize);
    for idx in 0..(dt_entry_count as usize) {
        let base = entries_start + idx * (dt_entry_size as usize);
        let dt_size = read_be_u32(data, base, "dt_size")?;
        let dt_offset = read_be_u32(data, base + 4, "dt_offset")?;
        let id = read_be_u32(data, base + 8, "id")?;
        let rev = read_be_u32(data, base + 12, "rev")?;
        let custom = [
            read_be_u32(data, base + 16, "custom0")?,
            read_be_u32(data, base + 20, "custom1")?,
            read_be_u32(data, base + 24, "custom2")?,
            read_be_u32(data, base + 28, "custom3")?,
        ];

        let compression = if version == 1 {
            DtboCompression::from_flags(custom[0])?
        } else {
            DtboCompression::None
        };

        // Validate payload range inside image.
        let end = (dt_offset as usize)
            .checked_add(dt_size as usize)
            .ok_or_else(|| CkError::invalid_format("dtbo", "entry payload offset overflow"))?;
        if end > data.len() {
            return Err(CkError::invalid_format(
                "dtbo",
                format!(
                    "DTBO entry {idx} payload out of bounds: offset {dt_offset}, size {dt_size}, file len {}",
                    data.len()
                ),
            ));
        }

        entries.push(DtboEntryMeta {
            dt_size,
            dt_offset,
            id,
            rev,
            custom,
            compression,
        });
    }

    Ok(DtboInfo {
        magic,
        total_size,
        header_size,
        dt_entry_size,
        dt_entry_count,
        dt_entries_offset,
        page_size,
        version,
        entries,
    })
}

fn decompress_dt_entry(raw: &[u8], compression: DtboCompression) -> CkResult<Vec<u8>> {
    match compression {
        DtboCompression::None => Ok(raw.to_vec()),
        DtboCompression::Zlib => {
            let mut out = Vec::new();
            let mut dec = ZlibDecoder::new(raw);
            dec.read_to_end(&mut out)?;
            Ok(out)
        }
        DtboCompression::Gzip => {
            let mut out = Vec::new();
            let mut dec = GzDecoder::new(raw);
            dec.read_to_end(&mut out)?;
            Ok(out)
        }
    }
}

fn compress_dt_entry(raw: &[u8], compression: DtboCompression) -> CkResult<Vec<u8>> {
    match compression {
        DtboCompression::None => Ok(raw.to_vec()),
        DtboCompression::Zlib => {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw)?;
            Ok(enc.finish()?)
        }
        DtboCompression::Gzip => {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw)?;
            Ok(enc.finish()?)
        }
    }
}

/// Inspect an Android DTBO image (`0xD7B7AB1E`, v0 or v1).
pub fn inspect_dtbo(path: &Path) -> CkResult<DtboInfo> {
    let data = fs::read(path)?;
    parse_dtbo_bytes(&data)
}

/// Dump all entries from a DTBO image to `out_dir/dtbo.0`, `dtbo.1`, ... and write `dtbo_meta.json`.
pub fn dump_dtbo(src: &Path, out_dir: &Path, sink: &dyn ProgressSink) -> CkResult<DtboInfo> {
    sink.check_canceled()?;
    let data = fs::read(src)?;
    let info = parse_dtbo_bytes(&data)?;

    fs::create_dir_all(out_dir)?;

    let total = info.entries.len();
    for (idx, entry) in info.entries.iter().enumerate() {
        sink.check_canceled()?;
        let start = entry.dt_offset as usize;
        let end = start + entry.dt_size as usize;
        let payload = decompress_dt_entry(&data[start..end], entry.compression)?;
        write_file_atomic(&out_dir.join(format!("dtbo.{idx}")), &payload)?;
        if total > 0 {
            let pct = ((idx + 1) as f32 / total as f32) * 95.0;
            sink.progress(Some(pct), &format!("Extracted dtbo.{idx}"));
        }
    }

    let meta_json = serde_json::to_vec_pretty(&info)?;
    write_file_atomic(&out_dir.join("dtbo_meta.json"), &meta_json)?;
    sink.progress(Some(100.0), "DTBO dump complete");
    Ok(info)
}

/// Create a DTBO image from an unpacked directory containing `dtbo_meta.json` (optional)
/// and `dtbo.0`, `dtbo.1`, ...
pub fn create_dtbo(
    unpacked_dir: &Path,
    out_img: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<DtboInfo> {
    sink.check_canceled()?;
    if !unpacked_dir.is_dir() {
        return Err(CkError::NotFound(format!(
            "DTBO source directory not found: {}",
            unpacked_dir.display()
        )));
    }

    let meta_path = unpacked_dir.join("dtbo_meta.json");
    let (magic, page_size, version, seed_entries) = if meta_path.is_file() {
        let raw = fs::read(&meta_path)?;
        let parsed: DtboInfo = serde_json::from_slice(&raw)?;
        (
            if parsed.magic == ACPIO_MAGIC {
                ACPIO_MAGIC
            } else {
                DTBO_MAGIC
            },
            parsed.page_size,
            parsed.version.min(1),
            parsed.entries,
        )
    } else {
        // Discover sequential dtbo.0, dtbo.1, ... files when no metadata JSON is present.
        let mut discovered = Vec::new();
        let mut idx = 0usize;
        while unpacked_dir.join(format!("dtbo.{idx}")).is_file() {
            discovered.push(DtboEntryMeta {
                dt_size: 0,
                dt_offset: 0,
                id: 0,
                rev: 0,
                custom: [0; 4],
                compression: DtboCompression::None,
            });
            idx += 1;
        }
        (DTBO_MAGIC, 2048, 0, discovered)
    };

    if seed_entries.is_empty() {
        return Err(CkError::InvalidArgument(format!(
            "no DTBO entries found in {}",
            unpacked_dir.display()
        )));
    }

    let entry_count = u32::try_from(seed_entries.len())
        .map_err(|_| CkError::InvalidArgument("too many DTBO entries".to_string()))?;
    let header_size = DT_TABLE_HEADER_SIZE;
    let dt_entry_size = DT_ENTRY_HEADER_SIZE;
    let dt_entries_offset = header_size;
    let metadata_size = header_size
        .checked_add(
            entry_count
                .checked_mul(dt_entry_size)
                .ok_or_else(|| CkError::InvalidArgument("DTBO table size overflow".to_string()))?,
        )
        .ok_or_else(|| CkError::InvalidArgument("DTBO header size overflow".to_string()))?;

    let mut payload_buf = Vec::new();
    let mut final_entries = Vec::with_capacity(seed_entries.len());
    let mut cur_offset = metadata_size;

    for (idx, mut entry) in seed_entries.into_iter().enumerate() {
        sink.check_canceled()?;
        let dt_path = unpacked_dir.join(format!("dtbo.{idx}"));
        if !dt_path.is_file() {
            return Err(CkError::NotFound(format!(
                "missing DTBO entry file: {}",
                dt_path.display()
            )));
        }
        let raw_blob = fs::read(&dt_path)?;
        let compression = if version == 1 {
            entry.compression
        } else {
            DtboCompression::None
        };
        let encoded = compress_dt_entry(&raw_blob, compression)?;
        let dt_size = u32::try_from(encoded.len())
            .map_err(|_| CkError::InvalidArgument(format!("dtbo.{idx} exceeds 4 GiB")))?;

        entry.dt_offset = cur_offset;
        entry.dt_size = dt_size;
        entry.compression = compression;
        if version == 1 {
            entry.custom[0] =
                (entry.custom[0] & !COMPRESSION_FORMAT_MASK) | compression.to_flag_bits();
        }

        cur_offset = cur_offset
            .checked_add(dt_size)
            .ok_or_else(|| CkError::InvalidArgument("DTBO total size exceeds 4 GiB".to_string()))?;
        payload_buf.extend_from_slice(&encoded);
        final_entries.push(entry);

        let pct = ((idx + 1) as f32 / entry_count as f32) * 90.0;
        sink.progress(Some(pct), &format!("Packed dtbo.{idx}"));
    }

    let total_size = cur_offset;
    let mut out = Vec::with_capacity(total_size as usize);

    // Table header (big-endian)
    for word in [
        magic,
        total_size,
        header_size,
        dt_entry_size,
        entry_count,
        dt_entries_offset,
        page_size,
        version,
    ] {
        out.extend_from_slice(&word.to_be_bytes());
    }

    // Entry headers (big-endian)
    for e in &final_entries {
        for word in [
            e.dt_size,
            e.dt_offset,
            e.id,
            e.rev,
            e.custom[0],
            e.custom[1],
            e.custom[2],
            e.custom[3],
        ] {
            out.extend_from_slice(&word.to_be_bytes());
        }
    }

    out.extend_from_slice(&payload_buf);
    write_file_atomic(out_img, &out)?;

    sink.progress(Some(100.0), "DTBO image created");

    Ok(DtboInfo {
        magic,
        total_size,
        header_size,
        dt_entry_size,
        dt_entry_count: entry_count,
        dt_entries_offset,
        page_size,
        version,
        entries: final_entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ck_common::NoopSink;
    use tempfile::TempDir;

    #[test]
    fn preserves_explicit_zero_page_size_and_defaults_only_without_metadata() {
        let dir = TempDir::new().unwrap();
        let image = dir.path().join("test.img");
        fs::write(dir.path().join("dtbo.0"), b"overlay").unwrap();
        let mut meta = create_dtbo(dir.path(), &image, &NoopSink::new()).unwrap();
        assert_eq!(meta.page_size, 2048);
        meta.page_size = 0;
        fs::write(
            dir.path().join("dtbo_meta.json"),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        create_dtbo(dir.path(), &image, &NoopSink::new()).unwrap();
        assert_eq!(inspect_dtbo(&image).unwrap().page_size, 0);
    }

    #[test]
    fn roundtrip_dtbo_v0_exact_byte_equality() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();
        let src_dir = tmp.path().join("src_v0");
        fs::create_dir_all(&src_dir).expect("mkdir");

        let dt0 = b"\xd0\x0d\xfe\xedDT_OVERLAY_0".repeat(32);
        let dt1 = b"\xd0\x0d\xfe\xedDT_OVERLAY_1".repeat(48);
        fs::write(src_dir.join("dtbo.0"), &dt0).expect("write dt0");
        fs::write(src_dir.join("dtbo.1"), &dt1).expect("write dt1");

        let meta = DtboInfo {
            magic: DTBO_MAGIC,
            total_size: 0,
            header_size: DT_TABLE_HEADER_SIZE,
            dt_entry_size: DT_ENTRY_HEADER_SIZE,
            dt_entry_count: 2,
            dt_entries_offset: DT_TABLE_HEADER_SIZE,
            page_size: 4096,
            version: 0,
            entries: vec![
                DtboEntryMeta {
                    dt_size: 0,
                    dt_offset: 0,
                    id: 0x100,
                    rev: 0x01,
                    custom: [1, 2, 3, 4],
                    compression: DtboCompression::None,
                },
                DtboEntryMeta {
                    dt_size: 0,
                    dt_offset: 0,
                    id: 0x200,
                    rev: 0x02,
                    custom: [5, 6, 7, 8],
                    compression: DtboCompression::None,
                },
            ],
        };
        fs::write(
            src_dir.join("dtbo_meta.json"),
            serde_json::to_vec_pretty(&meta).expect("json"),
        )
        .expect("write meta");

        let img1 = tmp.path().join("dtbo1.img");
        let created = create_dtbo(&src_dir, &img1, &sink).expect("create1");
        assert_eq!(created.dt_entry_count, 2);
        assert_eq!(created.version, 0);

        let inspected = inspect_dtbo(&img1).expect("inspect");
        assert_eq!(inspected, created);

        let dump_dir = tmp.path().join("dumped_v0");
        let dumped = dump_dtbo(&img1, &dump_dir, &sink).expect("dump");
        assert_eq!(dumped, created);
        assert_eq!(fs::read(dump_dir.join("dtbo.0")).expect("read dt0"), dt0);
        assert_eq!(fs::read(dump_dir.join("dtbo.1")).expect("read dt1"), dt1);

        let img2 = tmp.path().join("dtbo2.img");
        let recreated = create_dtbo(&dump_dir, &img2, &sink).expect("create2");
        assert_eq!(recreated, created);
        assert_eq!(
            fs::read(&img1).expect("img1"),
            fs::read(&img2).expect("img2"),
            "DTBO v0 roundtrip must be byte-for-byte identical"
        );
    }

    #[test]
    fn roundtrip_dtbo_v1_compressed_entries() {
        let tmp = TempDir::new().expect("tempdir");
        let sink = NoopSink::new();
        let src_dir = tmp.path().join("src_v1");
        fs::create_dir_all(&src_dir).expect("mkdir");

        let dt0 = b"\xd0\x0d\xfe\xedZLIB_DT_OVERLAY_DATA_".repeat(64);
        let dt1 = b"\xd0\x0d\xfe\xedGZIP_DT_OVERLAY_DATA_".repeat(64);
        fs::write(src_dir.join("dtbo.0"), &dt0).expect("write dt0");
        fs::write(src_dir.join("dtbo.1"), &dt1).expect("write dt1");

        let meta = DtboInfo {
            magic: DTBO_MAGIC,
            total_size: 0,
            header_size: DT_TABLE_HEADER_SIZE,
            dt_entry_size: DT_ENTRY_HEADER_SIZE,
            dt_entry_count: 2,
            dt_entries_offset: DT_TABLE_HEADER_SIZE,
            page_size: 2048,
            version: 1,
            entries: vec![
                DtboEntryMeta {
                    dt_size: 0,
                    dt_offset: 0,
                    id: 0x0a,
                    rev: 0x01,
                    custom: [0x01, 10, 20, 30],
                    compression: DtboCompression::Zlib,
                },
                DtboEntryMeta {
                    dt_size: 0,
                    dt_offset: 0,
                    id: 0x0b,
                    rev: 0x02,
                    custom: [0x02, 40, 50, 60],
                    compression: DtboCompression::Gzip,
                },
            ],
        };
        fs::write(
            src_dir.join("dtbo_meta.json"),
            serde_json::to_vec_pretty(&meta).expect("json"),
        )
        .expect("write meta");

        let img1 = tmp.path().join("dtbo_v1_1.img");
        let created = create_dtbo(&src_dir, &img1, &sink).expect("create v1");
        assert_eq!(created.version, 1);
        assert_eq!(created.entries[0].compression, DtboCompression::Zlib);
        assert_eq!(created.entries[1].compression, DtboCompression::Gzip);

        let dump_dir = tmp.path().join("dumped_v1");
        dump_dtbo(&img1, &dump_dir, &sink).expect("dump v1");
        assert_eq!(fs::read(dump_dir.join("dtbo.0")).expect("dt0"), dt0);
        assert_eq!(fs::read(dump_dir.join("dtbo.1")).expect("dt1"), dt1);

        let img2 = tmp.path().join("dtbo_v1_2.img");
        let recreated = create_dtbo(&dump_dir, &img2, &sink).expect("recreate v1");
        assert_eq!(recreated, created);
        assert_eq!(
            fs::read(&img1).expect("img1"),
            fs::read(&img2).expect("img2")
        );
    }
}
