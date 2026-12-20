//! Primary and backup UEFI GPT. Inspection also accepts table-only dumps. Extraction
//! checks that every selected LBA is present before creating output files.
use crate::{add, extract, mul, overflow, sparse::Image, Extraction};
use byteorder::{ByteOrder, LittleEndian as Le};
use ck_common::{CkError, CkResult, NoopSink, ProgressSink};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GptHeader {
    pub revision: u32,
    pub header_size: u32,
    pub header_crc32: u32,
    pub current_lba: u64,
    pub backup_lba: u64,
    pub first_usable_lba: u64,
    pub last_usable_lba: u64,
    pub disk_guid: String,
    pub partition_entry_lba: u64,
    pub num_partition_entries: u32,
    pub partition_entry_size: u32,
    pub partition_entry_array_crc32: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GptPartitionEntry {
    /// One-based entry index, including unused slots.
    pub index: u32,
    pub type_guid: String,
    pub unique_guid: String,
    pub first_lba: u64,
    pub last_lba: u64,
    pub attributes: u64,
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GptInfo {
    pub sector_size: u32,
    pub header: GptHeader,
    pub partitions: Vec<GptPartitionEntry>,
}

fn invalid(detail: &str) -> CkError {
    CkError::invalid_format("GPT", detail)
}

fn guid(bytes: &[u8]) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{}-{}",
        Le::read_u32(bytes),
        Le::read_u16(&bytes[4..]),
        Le::read_u16(&bytes[6..]),
        hex::encode(&bytes[8..10]),
        hex::encode(&bytes[10..16])
    )
}

fn read_gpt(image: &mut Image, sink: &dyn ProgressSink) -> CkResult<GptInfo> {
    let mut error = invalid("primary and backup EFI PART signatures missing");
    for (sector, is_backup) in [(512u32, false), (4096, false), (4096, true), (512, true)] {
        if image.len < mul(sector.into(), 2)? {
            continue;
        }
        let mut buf = vec![0; sector as usize];
        let offset = if is_backup {
            image.len - u64::from(sector)
        } else {
            u64::from(sector)
        };
        image.read_at(offset, &mut buf)?;
        if &buf[..8] != b"EFI PART" {
            continue;
        }
        match parse(image, sector, is_backup, &mut buf, sink) {
            Ok(info) => return Ok(info),
            Err(CkError::Canceled) => return Err(CkError::Canceled),
            Err(e) => error = e,
        }
    }
    Err(error)
}

fn parse(
    image: &mut Image,
    sector_size: u32,
    is_backup: bool,
    buf: &mut [u8],
    sink: &dyn ProgressSink,
) -> CkResult<GptInfo> {
    let h = GptHeader {
        revision: Le::read_u32(&buf[8..]),
        header_size: Le::read_u32(&buf[12..]),
        header_crc32: Le::read_u32(&buf[16..]),
        current_lba: Le::read_u64(&buf[24..]),
        backup_lba: Le::read_u64(&buf[32..]),
        first_usable_lba: Le::read_u64(&buf[40..]),
        last_usable_lba: Le::read_u64(&buf[48..]),
        disk_guid: guid(&buf[56..72]),
        partition_entry_lba: Le::read_u64(&buf[72..]),
        num_partition_entries: Le::read_u32(&buf[80..]),
        partition_entry_size: Le::read_u32(&buf[84..]),
        partition_entry_array_crc32: Le::read_u32(&buf[88..]),
    };
    if !(92..=sector_size).contains(&h.header_size) {
        return Err(invalid("invalid header size"));
    }
    buf[16..20].fill(0);
    if crc32fast::hash(&buf[..h.header_size as usize]) != h.header_crc32 {
        return Err(CkError::Integrity("GPT header CRC32".into()));
    }
    let sector = u64::from(sector_size);
    let entry_size = h.partition_entry_size;
    let (primary, backup) = if is_backup {
        (h.backup_lba, h.current_lba)
    } else {
        (h.current_lba, h.backup_lba)
    };
    if h.revision >> 16 != 1
        || primary != 1
        || backup <= 1
        || h.partition_entry_lba < 2
        || h.first_usable_lba <= primary
        || h.first_usable_lba > h.last_usable_lba
        || h.last_usable_lba >= backup
        || h.num_partition_entries == 0
        || entry_size < 128
        || !entry_size.is_power_of_two()
    {
        return Err(invalid("invalid header fields or LBA range"));
    }
    let mut pos = mul(h.partition_entry_lba, sector)?;
    let len = mul(h.num_partition_entries.into(), entry_size.into())?;
    let end = add(pos, len)?;
    if len > 64 * 1024 * 1024 {
        return Err(invalid("entry array larger than 64 MiB"));
    }
    if is_backup {
        let header_offset = image.len - sector;
        let disk_header = mul(backup, sector)?;
        if h.partition_entry_lba <= h.last_usable_lba || end > disk_header {
            return Err(invalid("backup entries overlap usable LBAs or header"));
        }
        if end > image.len {
            // UFS dumps may reserve four sectors for just one sector of entries.
            // Keep that gap when present, or use the compact sector-aligned array.
            let span = disk_header - pos;
            pos = header_offset
                .checked_sub(span)
                .or_else(|| header_offset.checked_sub(len.div_ceil(sector) * sector))
                .ok_or_else(|| invalid("truncated backup entries"))?;
        } else if end > header_offset || disk_header != header_offset {
            return Err(invalid("backup header is not at its declared LBA"));
        }
    } else if end > image.len || end > mul(h.first_usable_lba, sector)? {
        return Err(invalid("entry array truncated or overlapping"));
    }
    let mut entries = vec![0; len as usize];
    let mut crc = crc32fast::Hasher::new();
    for part in entries.chunks_mut(crate::BUFFER) {
        sink.check_canceled()?;
        image.read_at(pos, part)?;
        pos = add(pos, part.len() as u64)?;
        crc.update(part);
    }
    if crc.finalize() != h.partition_entry_array_crc32 {
        return Err(CkError::Integrity("GPT entry array CRC32".into()));
    }
    let mut partitions = Vec::new();
    for (i, e) in entries.chunks_exact(entry_size as usize).enumerate() {
        sink.check_canceled()?;
        if e[..16] == [0; 16] {
            continue;
        }
        let first_lba = Le::read_u64(&e[32..]);
        let last_lba = Le::read_u64(&e[40..]);
        let growable =
            first_lba == h.last_usable_lba.saturating_add(1) && last_lba == h.last_usable_lba;
        let size_bytes = if growable {
            0
        } else if first_lba < h.first_usable_lba
            || last_lba > h.last_usable_lba
            || last_lba < first_lba
        {
            return Err(invalid("partition exceeds usable LBAs"));
        } else {
            mul(add(last_lba - first_lba, 1)?, sector)?
        };
        let words: Vec<_> = e[56..128]
            .chunks_exact(2)
            .map(Le::read_u16)
            .take_while(|&v| v != 0)
            .collect();
        let name =
            String::from_utf16(&words).map_err(|_| invalid("malformed UTF-16 partition name"))?;
        add(mul(first_lba, sector)?, size_bytes)?;
        partitions.push(GptPartitionEntry {
            index: u32::try_from(i)
                .map_err(|_| overflow())?
                .checked_add(1)
                .ok_or_else(overflow)?,
            type_guid: guid(&e[..16]),
            unique_guid: guid(&e[16..32]),
            first_lba,
            last_lba,
            attributes: Le::read_u64(&e[48..]),
            name,
            size_bytes,
        });
    }
    let mut ranges: Vec<_> = partitions
        .iter()
        .filter(|p| p.first_lba <= p.last_lba)
        .map(|p| (p.first_lba, p.last_lba))
        .collect();
    ranges.sort_unstable();
    if ranges.windows(2).any(|w| w[0].1 >= w[1].0) {
        return Err(invalid("overlapping partitions"));
    }
    Ok(GptInfo {
        sector_size,
        header: h,
        partitions,
    })
}

pub fn inspect_gpt(path: &Path) -> CkResult<GptInfo> {
    let sink = NoopSink::new();
    read_gpt(&mut Image::open(path, &sink)?, &sink)
}

pub fn extract_gpt_partitions(
    src: &Path,
    out_dir: &Path,
    filter: Option<&[String]>,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    let mut image = Image::open(src, sink)?;
    let info = read_gpt(&mut image, sink)?;
    let sector = u64::from(info.sector_size);
    let standalone_backup =
        info.header.current_lba > 1 && mul(info.header.current_lba, sector)? != image.len - sector;
    let mut jobs = Vec::new();
    for p in info.partitions {
        if filter.is_some_and(|f| !f.contains(&p.name)) {
            continue;
        }
        if p.size_bytes == 0 && p.first_lba > p.last_lba {
            if filter.is_some() {
                return Err(CkError::Unsupported(format!(
                    "{} is a growable GPT placeholder with no partition data",
                    p.name
                )));
            }
            continue;
        }
        if standalone_backup {
            return Err(CkError::Unsupported(
                "standalone backup GPT contains no partition data".into(),
            ));
        }
        let name = if p.name.is_empty() {
            format!("partition_{}", p.index)
        } else {
            p.name
        };
        jobs.push(Extraction {
            name,
            ranges: vec![(Some(mul(p.first_lba, sector)?), p.size_bytes)],
        });
    }
    extract(&mut image, src, out_dir, jobs, sink)
}
