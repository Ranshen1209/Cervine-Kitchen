//! Android liblp metadata and single-device super.img packing and extraction.
use crate::{
    add, extract, mul, output, overflow, report,
    sparse::{Encoder, Image},
    Extraction, BUFFER,
};
use byteorder::{ByteOrder, LittleEndian as Le, WriteBytesExt};
use ck_common::{sha256_bytes, CkError, CkResult, NoopSink, ProgressSink};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

mod dynamic;
pub use dynamic::*;

pub const LP_METADATA_GEOMETRY_MAGIC: u32 = 0x616c4467;
pub const LP_METADATA_HEADER_MAGIC: u32 = 0x414c5030;
pub const LP_METADATA_MAJOR_VERSION: u16 = 10;
pub const LP_METADATA_MINOR_VERSION_MAX: u16 = 2;
pub const LP_HEADER_FLAG_VIRTUAL_AB_DEVICE: u32 = 1;
pub const LP_PARTITION_ATTR_READONLY: u32 = 1;
pub const LP_PARTITION_ATTR_SLOT_SUFFIXED: u32 = 2;
pub const LP_PARTITION_ATTR_UPDATED: u32 = 4;
pub const LP_PARTITION_ATTR_DISABLED: u32 = 8;
pub const LP_TARGET_TYPE_LINEAR: u32 = 0;
pub const LP_TARGET_TYPE_ZERO: u32 = 1;

const SECTOR: u64 = 512;
const BLOCK: u64 = 4096;
const ALIGNMENT: u64 = 1024 * 1024;
const SLOT_SIZE: u32 = 65536;
const METADATA_START: u64 = 3 * BLOCK;
const TABLE_SIZES: [u32; 4] = [52, 24, 48, 64];

fn invalid(detail: &str) -> CkError {
    CkError::invalid_format("liblp", detail)
}
fn u32_len(len: usize) -> CkResult<u32> {
    u32::try_from(len).map_err(|_| overflow())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataGeometry {
    pub magic: u32,
    pub struct_size: u32,
    pub checksum: [u8; 32],
    pub metadata_max_size: u32,
    pub metadata_slot_count: u32,
    pub logical_block_size: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataTableDescriptor {
    pub offset: u32,
    pub num_entries: u32,
    pub entry_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataHeader {
    pub magic: u32,
    pub major_version: u16,
    pub minor_version: u16,
    pub header_size: u32,
    pub header_checksum: [u8; 32],
    pub tables_size: u32,
    pub tables_checksum: [u8; 32],
    pub partitions: LpMetadataTableDescriptor,
    pub extents: LpMetadataTableDescriptor,
    pub groups: LpMetadataTableDescriptor,
    pub block_devices: LpMetadataTableDescriptor,
    pub flags: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataPartition {
    pub name: String,
    pub attributes: u32,
    pub first_extent_index: u32,
    pub num_extents: u32,
    pub group_index: u32,
}

/// Public discriminants differ from the liblp on-disk codes. Always use
/// wire_value() when writing a target_type field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum LpExtentType {
    Linear = 1,
    Zero = 0,
}
impl LpExtentType {
    pub fn wire_value(self) -> u32 {
        match self {
            Self::Linear => LP_TARGET_TYPE_LINEAR,
            Self::Zero => LP_TARGET_TYPE_ZERO,
        }
    }
    fn from_wire(code: u32) -> CkResult<Self> {
        match code {
            LP_TARGET_TYPE_LINEAR => Ok(Self::Linear),
            LP_TARGET_TYPE_ZERO => Ok(Self::Zero),
            _ => Err(invalid("unknown extent target")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataExtent {
    pub num_sectors: u64,
    pub target_type: LpExtentType,
    pub target_data: u64,
    pub target_source: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataPartitionGroup {
    pub name: String,
    pub flags: u32,
    pub maximum_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LpMetadataBlockDevice {
    pub first_logical_sector: u64,
    pub alignment: u32,
    pub alignment_offset: u32,
    pub size: u64,
    pub partition_name: String,
    pub flags: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuperPartitionInfo {
    #[serde(flatten)]
    pub metadata: LpMetadataPartition,
    pub size_bytes: u64,
    pub group_name: String,
}
impl std::ops::Deref for SuperPartitionInfo {
    type Target = LpMetadataPartition;
    fn deref(&self) -> &Self::Target {
        &self.metadata
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuperGroupInfo {
    #[serde(flatten)]
    pub metadata: LpMetadataPartitionGroup,
    pub used_bytes: u64,
}
impl std::ops::Deref for SuperGroupInfo {
    type Target = LpMetadataPartitionGroup;
    fn deref(&self) -> &Self::Target {
        &self.metadata
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuperSlotMode {
    #[default]
    AOnly,
    VirtualAb,
    Ab,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuperInfo {
    pub sparse: bool,
    pub slot_mode: SuperSlotMode,
    pub geometry: LpMetadataGeometry,
    pub header: LpMetadataHeader,
    pub partitions: Vec<SuperPartitionInfo>,
    pub extents: Vec<LpMetadataExtent>,
    pub groups: Vec<SuperGroupInfo>,
    pub block_devices: Vec<LpMetadataBlockDevice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SuperPackConfig {
    pub output_path: PathBuf,
    /// (logical name, raw or Android sparse image). A/B adds an empty
    /// opposite slot unless the caller supplies both suffixed names.
    pub partitions: Vec<(String, PathBuf)>,
    pub group_name: String,
    pub block_device_name: String,
    /// Zero auto-sizes the device, reserving two full slots for physical A/B.
    pub super_size_bytes: u64,
    pub slot_mode: SuperSlotMode,
    pub sparse: bool,
    pub readonly: bool,
}

impl Default for SuperPackConfig {
    fn default() -> Self {
        Self {
            output_path: "super.img".into(),
            partitions: Vec::new(),
            group_name: "dynamic_partitions".into(),
            block_device_name: "super".into(),
            super_size_bytes: 0,
            slot_mode: SuperSlotMode::AOnly,
            sparse: false,
            readonly: true,
        }
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 36
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        && !name.ends_with('.')
}
fn name_from(bytes: &[u8]) -> CkResult<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let name = std::str::from_utf8(&bytes[..end]).map_err(|_| invalid("non-ASCII name"))?;
    if !valid_name(name) || bytes[end..].iter().any(|&b| b != 0) {
        return Err(invalid("invalid name"));
    }
    Ok(name.to_owned())
}

fn geometry(image: &mut Image, offset: u64) -> CkResult<LpMetadataGeometry> {
    let mut buf = [0u8; 52];
    image.read_at(offset, &mut buf)?;
    let g = LpMetadataGeometry {
        magic: Le::read_u32(&buf),
        struct_size: Le::read_u32(&buf[4..]),
        checksum: buf[8..40].try_into().map_err(|_| overflow())?,
        metadata_max_size: Le::read_u32(&buf[40..]),
        metadata_slot_count: Le::read_u32(&buf[44..]),
        logical_block_size: Le::read_u32(&buf[48..]),
    };
    if g.magic != LP_METADATA_GEOMETRY_MAGIC || g.struct_size != 52 {
        return Err(invalid("invalid geometry"));
    }
    buf[8..40].fill(0);
    if sha256_bytes(&buf) != g.checksum {
        return Err(CkError::Integrity("liblp geometry SHA-256".into()));
    }
    if g.metadata_slot_count == 0
        || g.metadata_max_size == 0
        || g.metadata_max_size % 512 != 0
        || g.logical_block_size < 512
        || g.logical_block_size % 512 != 0
        || metadata_end(&g)? > image.len
    {
        return Err(invalid("geometry out of range"));
    }
    Ok(g)
}

fn metadata_end(g: &LpMetadataGeometry) -> CkResult<u64> {
    add(
        METADATA_START,
        mul(
            2,
            mul(g.metadata_slot_count.into(), g.metadata_max_size.into())?,
        )?,
    )
}

fn descriptor(b: &[u8]) -> LpMetadataTableDescriptor {
    LpMetadataTableDescriptor {
        offset: Le::read_u32(b),
        num_entries: Le::read_u32(&b[4..]),
        entry_size: Le::read_u32(&b[8..]),
    }
}

fn header(
    image: &mut Image,
    offset: u64,
    g: &LpMetadataGeometry,
) -> CkResult<(LpMetadataHeader, Vec<u8>)> {
    let mut b = [0; 256];
    image.read_at(offset, &mut b)?;
    let minor = Le::read_u16(&b[6..]);
    let size = Le::read_u32(&b[8..]);
    if Le::read_u32(&b) != LP_METADATA_HEADER_MAGIC
        || Le::read_u16(&b[4..]) != LP_METADATA_MAJOR_VERSION
        || minor > LP_METADATA_MINOR_VERSION_MAX
        || size != if minor < 2 { 128 } else { 256 }
    {
        return Err(invalid("invalid metadata header or unsupported version"));
    }
    let h = LpMetadataHeader {
        magic: LP_METADATA_HEADER_MAGIC,
        major_version: LP_METADATA_MAJOR_VERSION,
        minor_version: minor,
        header_size: size,
        header_checksum: b[12..44].try_into().map_err(|_| overflow())?,
        tables_size: Le::read_u32(&b[44..]),
        tables_checksum: b[48..80].try_into().map_err(|_| overflow())?,
        partitions: descriptor(&b[80..]),
        extents: descriptor(&b[92..]),
        groups: descriptor(&b[104..]),
        block_devices: descriptor(&b[116..]),
        flags: if minor == 2 {
            Le::read_u32(&b[128..])
        } else {
            0
        },
    };
    b[12..44].fill(0);
    if sha256_bytes(&b[..size as usize]) != h.header_checksum {
        return Err(CkError::Integrity("liblp header SHA-256".into()));
    }
    if add(size.into(), h.tables_size.into())? > u64::from(g.metadata_max_size)
        || h.tables_size > 16 * 1024 * 1024
    {
        return Err(invalid(
            "tables exceed metadata slot or 16 MiB safety limit",
        ));
    }
    let mut spans = Vec::new();
    for (d, width) in [h.partitions, h.extents, h.groups, h.block_devices]
        .into_iter()
        .zip(TABLE_SIZES)
    {
        let end = add(
            d.offset.into(),
            mul(d.num_entries.into(), d.entry_size.into())?,
        )?;
        if d.entry_size != width || end > h.tables_size.into() {
            return Err(invalid("invalid table descriptor"));
        }
        if d.num_entries != 0 {
            spans.push((u64::from(d.offset), end));
        }
    }
    spans.sort_unstable();
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(invalid("overlapping tables"));
    }
    let mut tables = vec![0; h.tables_size as usize];
    image.read_at(add(offset, size.into())?, &mut tables)?;
    if sha256_bytes(&tables) != h.tables_checksum {
        return Err(CkError::Integrity("liblp tables SHA-256".into()));
    }
    Ok((h, tables))
}

// Offsets, record widths and row counts have already been checked by header().
fn rows(data: &[u8], d: LpMetadataTableDescriptor) -> impl Iterator<Item = &[u8]> {
    data[d.offset as usize..]
        .chunks_exact(d.entry_size as usize)
        .take(d.num_entries as usize)
}

fn extent_slice<'a>(
    extents: &'a [LpMetadataExtent],
    p: &LpMetadataPartition,
) -> CkResult<&'a [LpMetadataExtent]> {
    let end = p
        .first_extent_index
        .checked_add(p.num_extents)
        .ok_or_else(overflow)?;
    extents
        .get(p.first_extent_index as usize..end as usize)
        .ok_or_else(|| invalid("invalid partition extent range"))
}

fn read_slot(image: &mut Image, g: &LpMetadataGeometry, offset: u64) -> CkResult<SuperInfo> {
    let (h, data) = header(image, offset, g)?;
    let mut block_devices = Vec::new();
    for b in rows(&data, h.block_devices) {
        let d = LpMetadataBlockDevice {
            first_logical_sector: Le::read_u64(b),
            alignment: Le::read_u32(&b[8..]),
            alignment_offset: Le::read_u32(&b[12..]),
            size: Le::read_u64(&b[16..]),
            partition_name: name_from(&b[24..60])?,
            flags: Le::read_u32(&b[60..]),
        };
        let first = mul(d.first_logical_sector, SECTOR)?;
        if first > d.size
            || d.size % SECTOR != 0
            || (block_devices.is_empty() && (first < metadata_end(g)? || d.size > image.len))
        {
            return Err(invalid(
                "block device outside super or overlapping metadata",
            ));
        }
        block_devices.push(d);
    }
    if block_devices.is_empty() {
        return Err(invalid("missing super block device"));
    }
    let mut groups = Vec::new();
    let mut names = HashSet::new();
    for b in rows(&data, h.groups) {
        let name = name_from(&b[..36])?;
        if !names.insert(name.clone()) {
            return Err(invalid("duplicate group name"));
        }
        let metadata = LpMetadataPartitionGroup {
            name,
            flags: Le::read_u32(&b[36..]),
            maximum_size: Le::read_u64(&b[40..]),
        };
        groups.push(SuperGroupInfo {
            metadata,
            used_bytes: 0,
        });
    }
    let mut extents = Vec::new();
    let mut physical = Vec::new();
    for b in rows(&data, h.extents) {
        let e = LpMetadataExtent {
            num_sectors: Le::read_u64(b),
            target_type: LpExtentType::from_wire(Le::read_u32(&b[8..]))?,
            target_data: Le::read_u64(&b[12..]),
            target_source: Le::read_u32(&b[20..]),
        };
        if e.num_sectors == 0 {
            return Err(invalid("empty extent"));
        }
        match e.target_type {
            LpExtentType::Zero => {
                if e.target_data != 0 || e.target_source != 0 {
                    return Err(invalid("invalid zero extent"));
                }
            }
            LpExtentType::Linear => {
                let d = block_devices
                    .get(e.target_source as usize)
                    .ok_or_else(|| invalid("unknown block device"))?;
                let end = add(e.target_data, e.num_sectors)?;
                if e.target_data < d.first_logical_sector || end > d.size / SECTOR {
                    return Err(invalid("extent outside device"));
                }
                physical.push((e.target_source, e.target_data, end));
            }
        }
        extents.push(e);
    }
    physical.sort_unstable();
    if physical
        .windows(2)
        .any(|w| w[0].0 == w[1].0 && w[0].2 > w[1].1)
    {
        return Err(invalid("overlapping extents"));
    }
    let mut partitions = Vec::new();
    let mut used = vec![false; extents.len()];
    names.clear();
    for b in rows(&data, h.partitions) {
        let p = LpMetadataPartition {
            name: name_from(&b[..36])?,
            attributes: Le::read_u32(&b[36..]),
            first_extent_index: Le::read_u32(&b[40..]),
            num_extents: Le::read_u32(&b[44..]),
            group_index: Le::read_u32(&b[48..]),
        };
        if !names.insert(p.name.clone())
            || p.attributes & !(if h.minor_version == 0 { 3 } else { 15 }) != 0
        {
            return Err(invalid("duplicate partition name or unknown attributes"));
        }
        let group = groups
            .get_mut(p.group_index as usize)
            .ok_or_else(|| invalid("unknown partition group"))?;
        let mut size_bytes = 0;
        for (e, taken) in extent_slice(&extents, &p)?
            .iter()
            .zip(&mut used[p.first_extent_index as usize..])
        {
            if *taken {
                return Err(invalid("extent assigned to multiple partitions"));
            }
            *taken = true;
            size_bytes = add(size_bytes, mul(e.num_sectors, SECTOR)?)?;
        }
        group.used_bytes = add(group.used_bytes, size_bytes)?;
        if group.maximum_size != 0 && group.used_bytes > group.maximum_size {
            return Err(invalid("group exceeds capacity"));
        }
        partitions.push(SuperPartitionInfo {
            metadata: p,
            size_bytes,
            group_name: group.name.clone(),
        });
    }
    let slot_mode = if h.flags & LP_HEADER_FLAG_VIRTUAL_AB_DEVICE != 0 {
        SuperSlotMode::VirtualAb
    } else if g.metadata_slot_count >= 3
        || partitions.iter().any(|p| {
            p.name
                .strip_suffix("_b")
                .is_some_and(|base| names.contains(&format!("{base}_a")))
        })
    {
        SuperSlotMode::Ab
    } else {
        SuperSlotMode::AOnly
    };
    Ok(SuperInfo {
        sparse: image.sparse(),
        geometry: g.clone(),
        header: h,
        partitions,
        extents,
        groups,
        block_devices,
        slot_mode,
    })
}

fn inspect(image: &mut Image) -> CkResult<SuperInfo> {
    let g = geometry(image, BLOCK).or_else(|_| geometry(image, 2 * BLOCK))?;
    let backup = add(
        METADATA_START,
        mul(g.metadata_max_size.into(), g.metadata_slot_count.into())?,
    )?;
    // Recover only from the matching slot. Other slots may hold different OTA states.
    read_slot(image, &g, METADATA_START)
        .or_else(|primary| read_slot(image, &g, backup).map_err(|_| primary))
}

pub fn inspect_super(path: &Path) -> CkResult<SuperInfo> {
    inspect(&mut Image::open(path, &NoopSink::new())?)
}

pub fn unpack_super(
    src: &Path,
    out_dir: &Path,
    filter: Option<&[String]>,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    let mut image = Image::open(src, sink)?;
    let info = inspect(&mut image)?;
    let mut jobs = Vec::new();
    for p in &info.partitions {
        if filter.is_some_and(|f| !f.contains(&p.name)) {
            continue;
        }
        let mut ranges = Vec::new();
        for e in extent_slice(&info.extents, p)? {
            if e.target_source != 0 {
                return Err(CkError::Unsupported(
                    "extent needs an additional physical image".into(),
                ));
            }
            let offset = match e.target_type {
                LpExtentType::Linear => Some(mul(e.target_data, SECTOR)?),
                LpExtentType::Zero => None,
            };
            ranges.push((offset, mul(e.num_sectors, SECTOR)?));
        }
        jobs.push(Extraction {
            name: p.name.clone(),
            ranges,
        });
    }
    extract(&mut image, src, out_dir, jobs, sink)
}

struct Part {
    name: String,
    group: u32,
    offset: u64,
    size: u64,
    image: Option<Image>,
}

fn aligned(value: u64, unit: u64) -> CkResult<u64> {
    mul(value.div_ceil(unit), unit)
}

fn layout(cfg: &SuperPackConfig, sink: &dyn ProgressSink) -> CkResult<(Vec<Part>, u64)> {
    if !valid_name(&cfg.group_name) || !valid_name(&cfg.block_device_name) {
        return Err(invalid("invalid group or block device name"));
    }
    let mut parts = Vec::new();
    let mut names = HashSet::new();
    let mut next = ALIGNMENT;
    let ab = cfg.slot_mode != SuperSlotMode::AOnly;
    let dest = cfg.output_path.canonicalize().ok();
    for (name, path) in &cfg.partitions {
        sink.check_canceled()?;
        if !valid_name(name) {
            return Err(invalid("invalid partition name"));
        }
        if dest
            .as_ref()
            .is_some_and(|p| path.canonicalize().is_ok_and(|q| q == *p))
        {
            return Err(CkError::InvalidPath(path.clone()));
        }
        let (name, group) = if !ab || name.ends_with("_a") {
            (name.clone(), 1)
        } else if name.ends_with("_b") {
            (name.clone(), 2)
        } else {
            (format!("{name}_a"), 1)
        };
        if !valid_name(&name) || !names.insert(name.clone()) {
            return Err(invalid("invalid or duplicate partition name"));
        }
        let image = Image::open(path, sink)?;
        let offset = aligned(next, ALIGNMENT)?;
        let size = aligned(image.len, BLOCK)?;
        if size != 0 {
            next = add(offset, size)?;
        }
        parts.push(Part {
            name,
            group,
            offset,
            size,
            image: Some(image),
        });
    }
    if ab {
        for i in 0..parts.len() {
            let p = &parts[i];
            let group = if p.group == 1 { 2 } else { 1 };
            let base = p
                .name
                .strip_suffix("_a")
                .or_else(|| p.name.strip_suffix("_b"))
                .ok_or_else(|| invalid("missing slot suffix"))?;
            let name = format!("{base}_{}", if group == 1 { "a" } else { "b" });
            if names.insert(name.clone()) {
                parts.push(Part {
                    name,
                    group,
                    offset: 0,
                    size: 0,
                    image: None,
                });
            }
        }
    }
    // Physical A/B reserves equal budgets even when one group is empty.
    // Explicit devices must fit the actual layout and both logical budgets.
    // Auto-size also reserves the larger slot's alignment gaps in both slots.
    let mut minimum = next;
    if cfg.slot_mode == SuperSlotMode::Ab {
        let mut slot_bytes = [0u64; 2];
        for part in &parts {
            let used = &mut slot_bytes[usize::from(part.group == 2)];
            let bytes = if cfg.super_size_bytes == 0 {
                aligned(part.size, ALIGNMENT)?
            } else {
                part.size
            };
            *used = add(*used, bytes)?;
        }
        // In liblp a zero maximum denotes an unlimited group.
        let per_slot = aligned(slot_bytes[0].max(slot_bytes[1]).max(1), ALIGNMENT)?;
        minimum = minimum.max(add(ALIGNMENT, mul(2, per_slot)?)?);
    }
    let size = if cfg.super_size_bytes == 0 {
        aligned(minimum, ALIGNMENT)?
    } else {
        cfg.super_size_bytes
    };
    if size < minimum || size % BLOCK != 0 || size > i64::MAX as u64 {
        return Err(CkError::InvalidArgument(
            "super capacity must be 4 KiB aligned and fit the requested slot layout".into(),
        ));
    }
    Ok((parts, size))
}

fn write_name(buf: &mut Vec<u8>, name: &str) -> CkResult<()> {
    if !valid_name(name) {
        return Err(invalid("invalid name or name exceeds 36 bytes"));
    }
    let mut bytes = [0; 36];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    buf.extend_from_slice(&bytes);
    Ok(())
}

// Build a single 1 MiB prefix with identical primary and backup copies.
fn prefix(cfg: &SuperPackConfig, parts: &[Part], size: u64) -> CkResult<Vec<u8>> {
    let mut prefix = vec![0; ALIGNMENT as usize];
    let slots: u32 = if cfg.slot_mode == SuperSlotMode::AOnly {
        2
    } else {
        3
    };
    let mut geometry = [0; 52];
    Le::write_u32(&mut geometry, LP_METADATA_GEOMETRY_MAGIC);
    Le::write_u32(&mut geometry[4..], 52);
    Le::write_u32(&mut geometry[40..], SLOT_SIZE);
    Le::write_u32(&mut geometry[44..], slots);
    Le::write_u32(&mut geometry[48..], BLOCK as u32);
    let checksum = sha256_bytes(&geometry);
    geometry[8..40].copy_from_slice(&checksum);
    for base in [4096, 8192] {
        prefix[base..base + 52].copy_from_slice(&geometry);
    }

    let mut tables: [Vec<u8>; 4] = Default::default();
    let [partitions, extents, groups, devices] = &mut tables;
    let mut extent_count = 0u32;
    for p in parts {
        write_name(partitions, &p.name)?;
        partitions.write_u32::<Le>(u32::from(cfg.readonly))?;
        partitions.write_u32::<Le>(extent_count)?;
        partitions.write_u32::<Le>(u32::from(p.size != 0))?;
        partitions.write_u32::<Le>(p.group)?;
        if p.size != 0 {
            extents.write_u64::<Le>(p.size / SECTOR)?;
            extents.write_u32::<Le>(LpExtentType::Linear.wire_value())?;
            extents.write_u64::<Le>(p.offset / SECTOR)?;
            extents.write_u32::<Le>(0)?;
            extent_count = extent_count.checked_add(1).ok_or_else(overflow)?;
        }
    }
    write_name(groups, "default")?;
    groups.write_u32::<Le>(0)?;
    groups.write_u64::<Le>(0)?;
    let suffixes: &[&str] = if slots == 2 { &[""] } else { &["_a", "_b"] };
    let usable = size - ALIGNMENT;
    let group_max = match cfg.slot_mode {
        SuperSlotMode::Ab => usable / (2 * ALIGNMENT) * ALIGNMENT,
        SuperSlotMode::AOnly | SuperSlotMode::VirtualAb => usable,
    };
    for suffix in suffixes {
        let name = format!("{}{suffix}", cfg.group_name);
        if name == "default" {
            return Err(invalid("reserved group name"));
        }
        write_name(groups, &name)?;
        groups.write_u32::<Le>(0)?;
        groups.write_u64::<Le>(group_max)?;
    }
    devices.write_u64::<Le>(ALIGNMENT / SECTOR)?;
    devices.write_u32::<Le>(ALIGNMENT as u32)?;
    devices.write_u32::<Le>(0)?;
    devices.write_u64::<Le>(size)?;
    write_name(devices, &cfg.block_device_name)?;
    devices.write_u32::<Le>(0)?;

    let virtual_ab = cfg.slot_mode == SuperSlotMode::VirtualAb;
    let mut h = vec![0; if virtual_ab { 256 } else { 128 }];
    let hsize = u32_len(h.len())?;
    Le::write_u32(&mut h, LP_METADATA_HEADER_MAGIC);
    Le::write_u16(&mut h[4..], LP_METADATA_MAJOR_VERSION);
    Le::write_u16(&mut h[6..], if virtual_ab { 2 } else { 0 });
    Le::write_u32(&mut h[8..], hsize);
    if virtual_ab {
        Le::write_u32(&mut h[128..], LP_HEADER_FLAG_VIRTUAL_AB_DEVICE);
    }
    let mut body = Vec::new();
    for ((desc, table), width) in h[80..128].chunks_exact_mut(12).zip(tables).zip(TABLE_SIZES) {
        Le::write_u32(desc, u32_len(body.len())?);
        Le::write_u32(&mut desc[4..], u32_len(table.len())? / width);
        Le::write_u32(&mut desc[8..], width);
        body.extend_from_slice(&table);
    }
    if add(hsize.into(), body.len() as u64)? > SLOT_SIZE.into() {
        return Err(invalid("metadata exceeds 64 KiB slot"));
    }
    Le::write_u32(&mut h[44..], u32_len(body.len())?);
    h[48..80].copy_from_slice(&sha256_bytes(&body));
    let checksum = sha256_bytes(&h);
    h[12..44].copy_from_slice(&checksum);
    h.extend_from_slice(&body);
    for slot in prefix[METADATA_START as usize..]
        .chunks_exact_mut(SLOT_SIZE as usize)
        .take((2 * slots) as usize)
    {
        slot[..h.len()].copy_from_slice(&h);
    }
    Ok(prefix)
}

enum Destination<'a> {
    Raw(&'a mut File),
    Sparse(Encoder<'a>),
}
impl Destination<'_> {
    fn finish(self, size: u64, pos: u64) -> CkResult<()> {
        match self {
            Self::Raw(file) => file.set_len(size)?,
            Self::Sparse(mut encoder) => {
                encoder.skip(size.checked_sub(pos).ok_or_else(overflow)?)?;
                encoder.finish()?;
            }
        }
        Ok(())
    }
    fn push(&mut self, data: &[u8]) -> CkResult<()> {
        match self {
            Self::Raw(file) => Ok(file.write_all(data)?),
            Self::Sparse(encoder) => encoder.push(data),
        }
    }
    fn gap(&mut self, len: u64) -> CkResult<()> {
        match self {
            Self::Raw(file) => {
                file.seek(SeekFrom::Current(
                    i64::try_from(len).map_err(|_| overflow())?,
                ))?;
                Ok(())
            }
            Self::Sparse(encoder) => encoder.skip(len),
        }
    }
}

/// Pack a single physical device. Short input blocks are zero-padded to 4 KiB.
/// Sparse output is emitted directly, with no intermediate expanded image.
pub fn pack_super(config: &SuperPackConfig, sink: &dyn ProgressSink) -> CkResult<SuperInfo> {
    sink.check_canceled()?;
    let (mut parts, size) = layout(config, sink)?;
    let metadata = prefix(config, &parts, size)?;
    output(&config.output_path, |file| {
        let mut dst = if config.sparse {
            Destination::Sparse(Encoder::new(file, size, BLOCK as u32, 1024 * BUFFER)?)
        } else {
            Destination::Raw(file)
        };
        dst.push(&metadata)?;
        let mut pos = ALIGNMENT;
        let mut buf = vec![0; BUFFER];
        for part in &mut parts {
            sink.check_canceled()?;
            if part.size == 0 {
                continue;
            }
            let image = part
                .image
                .as_mut()
                .ok_or_else(|| invalid("missing partition image"))?;
            dst.gap(part.offset.checked_sub(pos).ok_or_else(overflow)?)?;
            let mut off = 0;
            while off < part.size {
                sink.check_canceled()?;
                let n = (part.size - off).min(BUFFER as u64) as usize;
                let actual = image
                    .len
                    .checked_sub(off)
                    .ok_or_else(overflow)?
                    .min(n as u64) as usize;
                image.read_at(off, &mut buf[..actual])?;
                buf[actual..n].fill(0);
                dst.push(&buf[..n])?;
                off = add(off, n as u64)?;
                pos = add(part.offset, off)?;
                report(sink, pos, size, &part.name)?;
            }
        }
        dst.finish(size, pos)?;
        let mut written = Image::from_file(file.try_clone()?, sink)?;
        let info = inspect(&mut written)?;
        report(sink, size, size, "lpmake")?;
        Ok(info)
    })
}
