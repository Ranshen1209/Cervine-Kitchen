//! CrAU v2 metadata and full-image extraction.
#[cfg(test)]
mod tests;
mod wire;

use crate::{check_name, publish, staging_file};
use byteorder::{BigEndian, ReadBytesExt};
use ck_common::{CkError, CkResult, ProgressSink};
use lzma_rust2::XzReader;
use rayon::prelude::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};
use tempfile::NamedTempFile;
use wire::{fields, Value};

const HEADER_SIZE: u64 = 24;
const BUFFER: usize = 128 * 1024;

fn invalid(detail: impl Into<String>) -> CkError {
    CkError::invalid_format("payload.bin", detail)
}

#[derive(Default, Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadInfo {
    pub version: u64,
    pub manifest_size: u64,
    pub metadata_signature_size: u32,
    /// Absolute start of operation data in the input file, including any ZIP prefix.
    pub data_offset: u64,
    pub block_size: u32,
    pub signatures_offset: Option<u64>,
    pub signatures_size: Option<u64>,
    pub minor_version: u32,
    pub partitions: Vec<PayloadPartitionInfo>,
    pub max_timestamp: i64,
    pub dynamic_partition_metadata: Option<DynamicPartitionMetadata>,
    pub partial_update: bool,
    pub security_patch_level: Option<String>,
}

#[derive(Default, Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicPartitionMetadata {
    pub groups: Vec<DynamicPartitionGroup>,
    pub snapshot_enabled: bool,
    pub vabc_enabled: bool,
    pub vabc_compression_param: Option<String>,
    pub cow_version: u32,
    pub threaded: bool,
    pub batch_writes: bool,
    pub compression_factor: u64,
}

#[derive(Default, Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicPartitionGroup {
    pub name: String,
    pub size: u64,
    pub partition_names: Vec<String>,
}

#[derive(Default, Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadPartitionInfo {
    pub name: String,
    pub size: u64,
    pub operation_count: usize,
    pub old_partition_info: Option<PartitionInfo>,
    pub new_partition_info: Option<PartitionInfo>,
    pub hash_tree_data_extent: Option<Extent>,
    pub hash_tree_extent: Option<Extent>,
    pub hash_tree_algorithm: Option<String>,
    pub hash_tree_salt: Option<Vec<u8>>,
    pub fec_data_extent: Option<Extent>,
    pub fec_extent: Option<Extent>,
    pub fec_roots: Option<u32>,
    #[serde(skip)]
    pub operations: Vec<InstallOperation>,
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct PartitionInfo {
    pub size: Option<u64>,
    pub hash: Option<[u8; 32]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationType {
    Replace,
    ReplaceBz,
    SourceCopy,
    Zero,
    Discard,
    ReplaceXz,
    ReplaceZstd,
    Unknown(u32),
}

#[derive(Clone, Debug)]
pub struct InstallOperation {
    pub kind: OperationType,
    pub data_offset: u64,
    pub data_length: u64,
    pub src_extents: Vec<Extent>,
    pub dst_extents: Vec<Extent>,
    pub dst_length: Option<u64>,
    pub data_sha256_hash: Option<[u8; 32]>,
    pub src_sha256_hash: Option<[u8; 32]>,
}

#[derive(Default, Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extent {
    pub start_block: u64,
    pub num_blocks: u64,
}

enum ByteRange {
    Data { start: u64, end: u64 },
    Hole(u64),
}

impl Extent {
    fn parse(input: &[u8]) -> CkResult<Self> {
        let e = Self::metadata(input)?;
        if e.num_blocks == 0 {
            return Err(invalid("empty extent"));
        }
        Ok(e)
    }

    // Optional verity metadata may explicitly describe an empty extent.
    fn metadata(input: &[u8]) -> CkResult<Self> {
        let mut e = Self::default();
        fields(input, |id, v| {
            match id {
                1 => e.start_block = v.number()?,
                2 => e.num_blocks = v.number()?,
                _ => (),
            }
            Ok(())
        })?;
        Ok(e)
    }

    fn bounds(&self, block_size: u32) -> CkResult<ByteRange> {
        let bytes = |b: u64| {
            b.checked_mul(u64::from(block_size))
                .ok_or_else(|| invalid("extent size overflow"))
        };
        if self.start_block == u64::MAX {
            return Ok(ByteRange::Hole(bytes(self.num_blocks)?));
        }
        let end = self
            .start_block
            .checked_add(self.num_blocks)
            .ok_or_else(|| invalid("extent end overflow"))?;
        Ok(ByteRange::Data {
            start: bytes(self.start_block)?,
            end: bytes(end)?,
        })
    }
}

fn hash(v: Value<'_>) -> CkResult<Option<[u8; 32]>> {
    let bytes = v.bytes()?;
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        bytes
            .try_into()
            .map_err(|_| invalid("invalid SHA-256 length"))?,
    ))
}

fn partition_info(input: &[u8]) -> CkResult<PartitionInfo> {
    let mut info = PartitionInfo::default();
    fields(input, |id, v| {
        match id {
            1 => info.size = Some(v.number()?),
            2 => info.hash = hash(v)?,
            _ => (),
        }
        Ok(())
    })?;
    Ok(info)
}

fn operation(input: &[u8]) -> CkResult<InstallOperation> {
    use OperationType::*;
    let mut kind = None;
    let mut op = InstallOperation {
        kind: Replace,
        data_offset: 0,
        data_length: 0,
        src_extents: vec![],
        dst_extents: vec![],
        dst_length: None,
        data_sha256_hash: None,
        src_sha256_hash: None,
    };
    fields(input, |id, v| {
        match id {
            1 => {
                kind = Some(match v.uint32()? {
                    0 => Replace,
                    1 => ReplaceBz,
                    4 => SourceCopy,
                    6 => Zero,
                    7 => Discard,
                    8 => ReplaceXz,
                    14 => ReplaceZstd,
                    n => Unknown(n),
                })
            }
            2 => op.data_offset = v.number()?,
            3 => op.data_length = v.number()?,
            4 => op.src_extents.push(Extent::parse(v.bytes()?)?),
            6 => op.dst_extents.push(Extent::parse(v.bytes()?)?),
            // AOSP uses varint 7 for dst_length and bytes 8 for the hash.
            // Accept the alternate length-delimited field 7 as well.
            7 if matches!(v, Value::Number(_)) => op.dst_length = Some(v.number()?),
            7 | 8 => {
                let digest = hash(v)?;
                if op.data_sha256_hash.is_some() && digest != op.data_sha256_hash {
                    return Err(invalid("conflicting operation hashes"));
                }
                op.data_sha256_hash = digest;
            }
            9 => op.src_sha256_hash = hash(v)?,
            _ => (),
        }
        Ok(())
    })?;
    op.kind = kind.ok_or_else(|| invalid("missing operation type"))?;
    Ok(op)
}

fn partition(input: &[u8]) -> CkResult<PayloadPartitionInfo> {
    let mut p = PayloadPartitionInfo::default();
    fields(input, |id, v| {
        match id {
            1 => p.name = v.string()?,
            6 => p.old_partition_info = Some(partition_info(v.bytes()?)?),
            7 => p.new_partition_info = Some(partition_info(v.bytes()?)?),
            8 => p.operations.push(operation(v.bytes()?)?),
            10 => p.hash_tree_data_extent = Some(Extent::metadata(v.bytes()?)?),
            11 => p.hash_tree_extent = Some(Extent::metadata(v.bytes()?)?),
            12 => p.hash_tree_algorithm = Some(v.string()?),
            13 => p.hash_tree_salt = Some(v.bytes()?.to_vec()),
            14 => p.fec_data_extent = Some(Extent::metadata(v.bytes()?)?),
            15 => p.fec_extent = Some(Extent::metadata(v.bytes()?)?),
            16 => p.fec_roots = Some(v.uint32()?),
            _ => (),
        }
        Ok(())
    })?;
    check_name(&p.name)?;
    p.operation_count = p.operations.len();
    Ok(p)
}

fn dynamic_metadata(input: &[u8]) -> CkResult<DynamicPartitionMetadata> {
    let mut meta = DynamicPartitionMetadata::default();
    fields(input, |id, v| {
        match id {
            1 => {
                let mut group = DynamicPartitionGroup::default();
                fields(v.bytes()?, |id, v| {
                    match id {
                        1 => group.name = v.string()?,
                        2 => group.size = v.number()?,
                        3 => group.partition_names.push(v.string()?),
                        _ => (),
                    }
                    Ok(())
                })?;
                if group.name.is_empty() {
                    return Err(invalid("missing dynamic group name"));
                }
                meta.groups.push(group);
            }
            2 => meta.snapshot_enabled = v.number()? != 0,
            3 => meta.vabc_enabled = v.number()? != 0,
            4 => meta.vabc_compression_param = Some(v.string()?),
            5 => meta.cow_version = v.uint32()?,
            6 => fields(v.bytes()?, |id, v| {
                match id {
                    1 => meta.threaded = v.number()? != 0,
                    2 => meta.batch_writes = v.number()? != 0,
                    _ => (),
                }
                Ok(())
            })?,
            7 => meta.compression_factor = v.number()?,
            _ => (),
        }
        Ok(())
    })?;
    Ok(meta)
}

fn validate(p: &mut PayloadPartitionInfo, bs: u32, blob_len: u64) -> CkResult<()> {
    let mut destinations = Vec::new();
    for op in &p.operations {
        if op.data_length != 0
            && op
                .data_offset
                .checked_add(op.data_length)
                .is_none_or(|end| end > blob_len)
        {
            return Err(invalid(format!(
                "{}: operation data outside payload",
                p.name
            )));
        }
        if op.dst_extents.is_empty() {
            return Err(invalid("missing destination extents"));
        }
        for e in &op.dst_extents {
            if let ByteRange::Data { start, end } = e.bounds(bs)? {
                destinations.push((start, end));
            }
        }
        for e in &op.src_extents {
            let ByteRange::Data { end, .. } = e.bounds(bs)? else {
                continue;
            };
            if p.old_partition_info
                .as_ref()
                .and_then(|i| i.size)
                .is_some_and(|s| end > s)
            {
                return Err(invalid("source extent outside old partition"));
            }
        }
    }
    destinations.sort_unstable();
    if destinations.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(invalid(format!("{}: overlapping destinations", p.name)));
    }
    let end = destinations.last().map_or(0, |e| e.1);
    p.size = p
        .new_partition_info
        .as_ref()
        .and_then(|i| i.size)
        .unwrap_or(end);
    if p.size > i64::MAX as u64 || end > p.size {
        return Err(invalid("invalid partition size or destination extent"));
    }
    Ok(())
}

fn locate_payload_slice(file: &mut File) -> CkResult<(u64, u64)> {
    let file_len = file.metadata()?.len();
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    match &magic {
        b"CrAU" => return Ok((0, file_len)),
        b"PK\x03\x04" => (),
        _ => return Err(invalid("bad magic")),
    }

    let zip_error = |e: zip::result::ZipError| invalid(format!("invalid OTA ZIP: {e}"));
    let mut archive = zip::ZipArchive::new(file).map_err(zip_error)?;
    let index = archive
        .file_names()
        .enumerate()
        .filter(|(_, name)| {
            name.rsplit('/')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case("payload.bin"))
        })
        .min_by_key(|(_, name)| name.contains('/'))
        .map(|(i, _)| i)
        .ok_or_else(|| invalid("payload.bin missing from OTA ZIP"))?;
    let directory = archive.central_directory_start();
    let entry = archive.by_index_raw(index).map_err(zip_error)?;
    if entry.compression() != zip::CompressionMethod::Stored {
        return Err(CkError::Unsupported(
            "payload.bin inside ZIP is compressed; extract payload.bin first".into(),
        ));
    }
    if entry.encrypted() {
        return Err(CkError::Unsupported(
            "encrypted payload.bin inside ZIP".into(),
        ));
    }
    let base = entry.data_start();
    let len = entry.size();
    if entry.compressed_size() != len
        || base
            .checked_add(len)
            .is_none_or(|end| end > directory || end > file_len)
    {
        return Err(invalid("invalid stored payload.bin range in ZIP"));
    }
    Ok((base, len))
}

pub fn inspect_payload(path: &Path) -> CkResult<PayloadInfo> {
    let mut file = File::open(path)?;
    let (base, len) = locate_payload_slice(&mut file)?;
    file.seek(SeekFrom::Start(base))?;
    let mut f = file.take(len);
    let mut magic = [0; 4];
    f.read_exact(&mut magic)?;
    if &magic != b"CrAU" {
        return Err(invalid("bad magic"));
    }
    let version = f.read_u64::<BigEndian>()?;
    if version != 2 {
        return Err(CkError::Unsupported(format!("payload version {version}")));
    }
    let manifest_size = f.read_u64::<BigEndian>()?;
    let metadata_signature_size = f.read_u32::<BigEndian>()?;
    let data_offset = HEADER_SIZE
        .checked_add(manifest_size)
        .and_then(|n| n.checked_add(u64::from(metadata_signature_size)))
        .filter(|&n| n <= len)
        .ok_or_else(|| invalid("metadata outside payload"))?;
    if manifest_size == 0 || manifest_size > 128 * 1024 * 1024 {
        return Err(invalid("manifest is empty or exceeds 128 MiB"));
    }
    let mut buf = vec![0; manifest_size as usize];
    f.read_exact(&mut buf)?;
    let mut info = PayloadInfo {
        version,
        manifest_size,
        metadata_signature_size,
        // Keep validation payload-relative. Only the extractor seeks in the container.
        data_offset: base
            .checked_add(data_offset)
            .ok_or_else(|| invalid("data offset overflow"))?,
        block_size: 4096,
        ..Default::default()
    };
    fields(&buf, |id, v| {
        match id {
            3 => info.block_size = v.uint32()?,
            4 => info.signatures_offset = Some(v.number()?),
            5 => info.signatures_size = Some(v.number()?),
            12 => info.minor_version = v.uint32()?,
            13 => info.partitions.push(partition(v.bytes()?)?),
            14 => info.max_timestamp = v.number()? as i64,
            15 => info.dynamic_partition_metadata = Some(dynamic_metadata(v.bytes()?)?),
            16 => info.partial_update = v.number()? != 0,
            18 => info.security_patch_level = Some(v.string()?),
            _ => (),
        }
        Ok(())
    })?;
    if info.block_size == 0 {
        return Err(invalid("zero block size"));
    }
    let mut blob_len = len - data_offset;
    if let (Some(start), Some(size)) = (info.signatures_offset, info.signatures_size) {
        if start.checked_add(size).is_none_or(|end| end > blob_len) {
            return Err(invalid("signatures outside payload"));
        }
        if size != 0 {
            blob_len = start;
        }
    }
    let mut names = HashSet::new();
    for p in &mut info.partitions {
        if !names.insert(p.name.to_ascii_lowercase()) {
            return Err(invalid("duplicate partition name"));
        }
        validate(p, info.block_size, blob_len)?;
    }
    Ok(info)
}

pub fn read_payload_properties(path: &Path) -> CkResult<BTreeMap<String, String>> {
    let mut props = BTreeMap::new();
    let text = fs::read_to_string(path)?;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .filter(|(k, _)| !k.trim().is_empty())
            .ok_or_else(|| {
                CkError::invalid_format("payload_properties.txt", "expected KEY=VALUE")
            })?;
        props.insert(key.trim().to_owned(), value.trim().to_owned());
    }
    Ok(props)
}

struct DigestReader<R> {
    inner: R,
    digest: Option<Sha256>,
}

impl<R: Read> Read for DigestReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some(hash) = &mut self.digest {
            hash.update(&buf[..n]);
        }
        Ok(n)
    }
}

fn verify(digest: Sha256, expected: [u8; 32], context: &str) -> CkResult<()> {
    if <[u8; 32]>::from(digest.finalize()) != expected {
        return Err(CkError::Integrity(format!("SHA-256 mismatch: {context}")));
    }
    Ok(())
}

// Feed a single sequential stream into the ordered, possibly fragmented destination.
fn scatter(
    input: &mut dyn Read,
    output: &mut File,
    extents: &[Extent],
    bs: u32,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let mut buf = vec![0; BUFFER];
    for e in extents {
        let range = e.bounds(bs)?;
        let mut remaining = match range {
            ByteRange::Data { start, end } => {
                output.seek(SeekFrom::Start(start))?;
                end - start
            }
            ByteRange::Hole(len) => len,
        };
        while remaining > 0 {
            sink.check_canceled()?;
            let n = remaining.min(BUFFER as u64) as usize;
            input.read_exact(&mut buf[..n])?;
            if matches!(range, ByteRange::Data { .. }) {
                output.write_all(&buf[..n])?;
            }
            remaining -= n as u64;
        }
    }
    if input.read(&mut [0])? != 0 {
        return Err(invalid("decoded data exceeds destination extents"));
    }
    Ok(())
}

// lzma-rust2 0.13.0's multi-stream mode rejects the next XZ magic byte
// and accepts partial padding at EOF. Decode one stream at a time instead.
struct XzStreams<R: BufRead>(Option<XzReader<R>>);

impl<R: BufRead> Read for XzStreams<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while let Some(mut decoder) = self.0.take() {
            match decoder.read(buf) {
                Ok(0) => {}
                result => {
                    self.0 = Some(decoder);
                    return result;
                }
            }
            // scatter's final one-byte read reaches here after footer verification.
            // A non-padding byte must start another complete stream.
            let mut input = decoder.into_inner();
            while input.fill_buf()?.first() == Some(&0) {
                let mut padding = [0; 4];
                input.read_exact(&mut padding)?;
                if padding != [0; 4] {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid XZ padding",
                    ));
                }
            }
            if !input.fill_buf()?.is_empty() {
                self.0 = Some(XzReader::new(input, false));
            }
        }
        Ok(0)
    }
}

struct SourceReader<'a> {
    file: &'a Mutex<File>,
    ranges: std::vec::IntoIter<ByteRange>,
    offset: Option<u64>,
    remaining: u64,
}

impl Read for SourceReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            (self.offset, self.remaining) = match self.ranges.next() {
                Some(ByteRange::Data { start, end }) => (Some(start), end - start),
                Some(ByteRange::Hole(len)) => (None, len),
                None => return Ok(0),
            };
        }
        let limit = self.remaining.min(buf.len() as u64) as usize;
        let n = if let Some(offset) = &mut self.offset {
            // Parallel operations share the same verified file, including its cursor.
            let mut file = self
                .file
                .lock()
                .map_err(|_| io::Error::other("source lock poisoned"))?;
            file.seek(SeekFrom::Start(*offset))?;
            let n = file.read(&mut buf[..limit])?;
            if n == 0 && limit != 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            *offset += n as u64;
            n
        } else {
            buf[..limit].fill(0);
            limit
        };
        self.remaining -= n as u64;
        Ok(n)
    }
}

struct Extractor<'a> {
    src: &'a Path,
    source_dir: Option<&'a Path>,
    info: &'a PayloadInfo,
    verify_hash: bool,
    sink: &'a dyn ProgressSink,
    completed: AtomicUsize,
    total: usize,
}

impl Extractor<'_> {
    fn verify_image(&self, file: &mut File, expected: [u8; 32], context: &str) -> CkResult<()> {
        let mut digest = Sha256::new();
        let mut buf = vec![0; BUFFER];
        file.rewind()?;
        loop {
            self.sink.check_canceled()?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
        verify(digest, expected, context)
    }

    fn source(&self, p: &PayloadPartitionInfo) -> CkResult<Option<Mutex<File>>> {
        if !p
            .operations
            .iter()
            .any(|op| op.kind == OperationType::SourceCopy)
        {
            return Ok(None);
        }
        let dir = self.source_dir.ok_or_else(|| {
            CkError::Unsupported(format!(
                "{}: SOURCE_COPY requires an old partition image",
                p.name
            ))
        })?;
        let mut file = File::open(dir.join(format!("{}.img", p.name)))?;
        if let Some(info) = p.old_partition_info.as_ref().filter(|_| self.verify_hash) {
            if let Some(size) = info.size {
                if file.metadata()?.len() != size {
                    return Err(CkError::Integrity(format!(
                        "{}: old partition size mismatch",
                        p.name
                    )));
                }
            }
            if let Some(expected) = info.hash {
                self.verify_image(&mut file, expected, &format!("{} old partition", p.name))?;
            }
        }
        Ok(Some(Mutex::new(file)))
    }

    fn apply(
        &self,
        op: &InstallOperation,
        p: &PayloadPartitionInfo,
        tmp: &NamedTempFile,
        old: Option<&Mutex<File>>,
    ) -> CkResult<()> {
        use OperationType::*;
        self.sink.check_canceled()?;
        let bs = self.info.block_size;
        if op.data_length == 0 && self.verify_hash {
            if let Some(expected) = op.data_sha256_hash {
                verify(Sha256::new(), expected, &format!("{} empty blob", p.name))?;
            }
        }
        match op.kind {
            Zero | Discard | SourceCopy if op.data_length != 0 => {
                return Err(invalid("unexpected blob for data-free operation"))
            }
            // All destinations were checked for overlap and the fresh file is zero-filled.
            Zero | Discard => return Ok(()),
            Unknown(kind) => {
                return Err(CkError::Unsupported(format!(
                    "{}: payload operation {kind}",
                    p.name
                )))
            }
            SourceCopy => {
                let ranges = op
                    .src_extents
                    .iter()
                    .map(|e| e.bounds(bs))
                    .collect::<CkResult<Vec<_>>>()?;
                let source = SourceReader {
                    file: old.ok_or_else(|| invalid("missing SOURCE_COPY image"))?,
                    offset: None,
                    ranges: ranges.into_iter(),
                    remaining: 0,
                };
                let mut reader = DigestReader {
                    inner: source,
                    digest: (self.verify_hash && op.src_sha256_hash.is_some()).then(Sha256::new),
                };
                scatter(
                    &mut reader,
                    &mut tmp.reopen()?,
                    &op.dst_extents,
                    bs,
                    self.sink,
                )?;
                if let (Some(digest), Some(expected)) = (reader.digest, op.src_sha256_hash) {
                    verify(digest, expected, &format!("{} source blocks", p.name))?;
                }
                return Ok(());
            }
            _ => (),
        }
        let mut file = File::open(self.src)?;
        let offset = self
            .info
            .data_offset
            .checked_add(op.data_offset)
            .ok_or_else(|| invalid("data offset overflow"))?;
        file.seek(SeekFrom::Start(offset))?;
        let mut blob = DigestReader {
            inner: file.take(op.data_length),
            digest: (self.verify_hash && op.data_sha256_hash.is_some()).then(Sha256::new),
        };
        // Separate file descriptions are essential: cloned handles share a seek position.
        let mut output = tmp.reopen()?;
        let mut write =
            |input: &mut dyn Read| scatter(input, &mut output, &op.dst_extents, bs, self.sink);
        match op.kind {
            Replace => write(&mut blob)?,
            ReplaceBz => write(&mut bzip2::read::MultiBzDecoder::new(&mut blob))?,
            ReplaceXz => {
                let decoder = XzReader::new(BufReader::new(&mut blob), false);
                write(&mut XzStreams(Some(decoder)))?;
            }
            ReplaceZstd => {
                let mut decoder = zstd::stream::read::Decoder::new(&mut blob)?;
                decoder.window_log_max(28)?;
                write(&mut decoder)?;
            }
            _ => return Err(invalid("expected replacement operation")),
        }
        if blob.inner.limit() != 0 {
            return Err(invalid("incomplete operation blob"));
        }
        if let (Some(digest), Some(expected)) = (blob.digest, op.data_sha256_hash) {
            verify(digest, expected, &format!("{} blob at {offset}", p.name))?;
        }
        Ok(())
    }

    fn extract(&self, p: &PayloadPartitionInfo, target: &Path) -> CkResult<NamedTempFile> {
        self.sink.check_canceled()?;
        for (kind, extent) in [
            ("verity hash tree", p.hash_tree_extent),
            ("FEC", p.fec_extent),
        ] {
            if extent.is_some_and(|e| e.num_blocks != 0) {
                return Err(CkError::Unsupported(format!(
                    "{}: {kind} reconstruction required",
                    p.name
                )));
            }
        }
        let old = self.source(p)?;
        let mut tmp = staging_file(target)?;
        tmp.as_file().set_len(p.size)?;
        p.operations.par_iter().try_for_each(|op| -> CkResult<()> {
            self.apply(op, p, &tmp, old.as_ref())?;
            let done = self.completed.fetch_add(1, Ordering::Relaxed) + 1;
            self.sink
                .progress(Some(99.0 * done as f32 / self.total as f32), &p.name);
            Ok(())
        })?;
        if let Some(expected) = p
            .new_partition_info
            .as_ref()
            .and_then(|i| i.hash)
            .filter(|_| self.verify_hash)
        {
            self.verify_image(tmp.as_file_mut(), expected, &p.name)?;
        }
        Ok(tmp)
    }
}

/// Extract full operations. Verification checks the hashes present in the manifest.
pub fn extract_payload_partitions(
    src: &Path,
    out_dir: &Path,
    filter: Option<&[String]>,
    verify_hash: bool,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    extract_payload_partitions_with_source(src, out_dir, None, filter, verify_hash, sink)
}

/// SOURCE_COPY reads the old image from `source_dir/<partition>.img`.
pub fn extract_payload_partitions_with_source(
    src: &Path,
    out_dir: &Path,
    source_dir: Option<&Path>,
    filter: Option<&[String]>,
    verify_hash: bool,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let info = inspect_payload(src)?;
    let selected: Vec<_> = info
        .partitions
        .iter()
        .filter(|p| filter.is_none_or(|names| names.is_empty() || names.contains(&p.name)))
        .collect();
    let extractor = Extractor {
        src,
        source_dir,
        info: &info,
        verify_hash,
        sink,
        completed: AtomicUsize::new(0),
        total: selected.iter().map(|p| p.operation_count).sum(),
    };
    let staged = selected
        .par_iter()
        .map(|p| {
            let target = out_dir.join(format!("{}.img", p.name));
            let file = extractor.extract(p, &target)?;
            Ok((file, target))
        })
        .collect::<CkResult<Vec<_>>>()?;
    sink.check_canceled()?;
    let mut paths = Vec::with_capacity(staged.len());
    for (file, target) in staged {
        publish(file, &target)?;
        paths.push(target);
    }
    sink.progress(Some(100.0), "payload.bin");
    Ok(paths)
}
