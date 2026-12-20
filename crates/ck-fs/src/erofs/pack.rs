//! Data is streamed first. With all extent index sizes known, assign NIDs,
//! then emit directory name tables and the metadata area.
use super::*;
use crate::fs_patch::{scan, security_attrs, validate_component, Hardlinks, PackConfig};
use ck_common::FsConfigEntry;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
};

const ZSTD_WINDOW_LOG: u8 = 16;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ErofsPackOptions {
    pub block_size: u32,
    pub volume_name: String,
    pub uuid: [u8; 16],
    pub build_time: u64,
    /// Use LZ4 full indexes where at least one block can be saved.
    pub lz4: bool,
}
impl Default for ErofsPackOptions {
    fn default() -> Self {
        Self {
            block_size: 4096,
            volume_name: String::new(),
            uuid: [0; 16],
            build_time: 0,
            lz4: false,
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErofsCompression {
    #[default]
    None,
    Lz4,
    Lz4hc,
    Deflate,
    Zstd,
}

/// Keep legacy exhaustive struct literals and the lz4 flag source compatible.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ErofsCompressionOptions {
    #[serde(flatten)]
    pub base: ErofsPackOptions,
    pub compression: ErofsCompression,
    /// LZ4HC level (1..=12) or Zstd level (clamped to 1..=19).
    pub lz4hc_level: u8,
}
impl Default for ErofsCompressionOptions {
    fn default() -> Self {
        Self {
            base: ErofsPackOptions::default(),
            compression: ErofsCompression::None,
            lz4hc_level: 9,
        }
    }
}
impl ErofsPackOptions {
    pub fn with_compression(self, compression: ErofsCompression) -> ErofsCompressionOptions {
        ErofsCompressionOptions {
            base: self,
            compression,
            ..Default::default()
        }
    }
}
impl From<&ErofsPackOptions> for ErofsCompressionOptions {
    fn from(opts: &ErofsPackOptions) -> Self {
        opts.clone().with_compression(if opts.lz4 {
            ErofsCompression::Lz4
        } else {
            ErofsCompression::None
        })
    }
}
impl From<&ErofsCompressionOptions> for ErofsCompressionOptions {
    fn from(opts: &ErofsCompressionOptions) -> Self {
        opts.clone()
    }
}
impl ErofsCompressionOptions {
    fn algorithm(&self) -> u8 {
        match self.compression {
            ErofsCompression::Deflate => 2,
            ErofsCompression::Zstd => 3,
            _ => 0,
        }
    }
    fn encode(&self, data: &[u8]) -> CkResult<Vec<u8>> {
        Ok(match self.compression {
            ErofsCompression::None => return Err(invalid("compression disabled")),
            ErofsCompression::Lz4 => lz4_flex::block::compress(data),
            ErofsCompression::Lz4hc => super::lz4hc::encode(data, self.lz4hc_level),
            ErofsCompression::Deflate => {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(data)?;
                encoder.finish()?
            }
            ErofsCompression::Zstd => {
                let level = i32::from(self.lz4hc_level).clamp(1, 19);
                let mut encoder = zstd::bulk::Compressor::new(level)?;
                encoder.window_log(u32::from(ZSTD_WINDOW_LOG))?;
                encoder.include_checksum(false)?;
                // erofs-utils needs an exact decoded size for each pcluster.
                encoder.include_contentsize(true)?;
                encoder.set_pledged_src_size(Some(data.len() as u64))?;
                encoder.compress(data)?
            }
        })
    }
}
struct Record {
    nid: u64,
    kind: u16,
    rule: FsConfigEntry,
    attrs: Vec<u8>,
    tail: Vec<u8>,
    layout: u16,
    addr: u32,
    size: u64,
    nlink: u32,
    parent: usize,
    children: Vec<(String, usize)>,
}
fn number(n: u64) -> CkResult<u32> {
    u32::try_from(n).map_err(|_| invalid("EROFS 32-bit limit exceeded"))
}
fn attribute(b: &mut Vec<u8>, name: &[u8], value: &[u8]) -> CkResult<()> {
    if b.is_empty() {
        b.resize(12, 0);
    }
    let len = u16::try_from(value.len()).map_err(|_| invalid("xattr too long"))?;
    b.extend([name.len() as u8, 6]);
    b.extend(len.to_le_bytes());
    b.extend_from_slice(name);
    b.extend_from_slice(value);
    b.resize(b.len().next_multiple_of(4), 0);
    Ok(())
}
fn attributes(rule: &FsConfigEntry, label: Option<&str>) -> CkResult<Vec<u8>> {
    let mut b = Vec::new();
    for (name, value) in security_attrs(rule, label)? {
        attribute(&mut b, name, &value)?;
    }
    Ok(b)
}
fn directory(nodes: &[Record], id: usize, bs: usize) -> CkResult<Vec<u8>> {
    let r = &nodes[id];
    let mut children = vec![(".", id), ("..", r.parent)];
    children.extend(r.children.iter().map(|(k, i)| (k.as_str(), *i)));
    children.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut dir = Vec::new();
    let mut first = 0;
    while first < children.len() {
        let mut last = first;
        let mut size = 0;
        while last < children.len() {
            let entry = 12 + children[last].0.len();
            if size + entry > bs {
                break;
            }
            size += entry;
            last += 1;
        }
        check(last > first, "directory name too long")?;
        let start = dir.len();
        dir.resize(start + size, 0);
        let mut off = (last - first) * 12;
        for (j, &(name, idx)) in children[first..last].iter().enumerate() {
            let pos = start + j * 12;
            put64(&mut dir, pos, nodes[idx].nid);
            put16(&mut dir, pos + 8, off as u16);
            dir[pos + 10] = match nodes[idx].kind {
                DIR => 2,
                LINK => 7,
                _ => 1,
            };
            dir[start + off..start + off + name.len()].copy_from_slice(name.as_bytes());
            off += name.len();
        }
        if last < children.len() {
            dir.resize(start + bs, 0);
        }
        first = last;
    }
    Ok(dir)
}
fn index(b: &mut Vec<u8>, kind: u16, block: u32) {
    b.extend(kind.to_le_bytes());
    b.extend([0, 0]);
    b.extend(block.to_le_bytes());
}
fn encode_file(
    input: &mut File,
    file: &mut File,
    r: &mut Record,
    opts: &ErofsCompressionOptions,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let bs = opts.base.block_size as usize;
    let start = file.stream_position()?;
    r.addr = number(start / bs as u64)?;
    r.size = input.metadata()?.len();
    check(
        r.size.div_ceil(bs as u64) <= u32::MAX as u64,
        "source file too large",
    )?;
    if r.size > 0 && r.size <= bs as u64 / 2 && 64 + r.attrs.len() as u64 + r.size <= bs as u64 {
        r.layout = 2;
        r.addr = u32::MAX;
        r.tail.resize(r.size as usize, 0);
        input.read_exact(&mut r.tail)?;
        return Ok(());
    }
    let compress = opts.compression != ErofsCompression::None && r.size > bs as u64;
    let mut indices = if compress { vec![0; 16] } else { Vec::new() };
    if compress {
        indices[6] = opts.algorithm();
    }
    let mut buffer = vec![0; (16 * bs).min(128 * 1024)];
    let mut remaining = r.size;
    let mut saved = false;
    while remaining > 0 {
        sink.check_canceled()?;
        let len = remaining.min(buffer.len() as u64) as usize;
        let data = &mut buffer[..len];
        input.read_exact(data)?;
        remaining -= len as u64;
        // Split a failed candidate into non-overlapping halves. This avoids
        // repeatedly re-encoding a sliding window of incompressible data.
        let mut pending = vec![&data[..]];
        while let Some(chunk) = pending.pop() {
            sink.check_canceled()?;
            let addr = number(file.stream_position()? / bs as u64)?;
            let n = chunk.len().div_ceil(bs);
            if compress && n > 1 {
                let candidate = opts.encode(chunk)?;
                // A leading zero is indistinguishable from pcluster padding.
                if candidate.len() <= bs && candidate.first().is_some_and(|&v| v != 0) {
                    file.write_all(&vec![0; bs - candidate.len()])?;
                    file.write_all(&candidate)?;
                    index(&mut indices, 1, addr);
                    for j in 1..n {
                        index(&mut indices, 2, j as u32 | (((n - j) as u32) << 16));
                    }
                    saved = true;
                    continue;
                }
                let (first, second) = chunk.split_at(n.div_ceil(2) * bs);
                pending.push(second);
                pending.push(first);
                continue;
            }
            if compress {
                index(&mut indices, 0, addr);
            }
            file.write_all(chunk)?;
            if chunk.len() % bs != 0 {
                file.write_all(&vec![0; bs - chunk.len() % bs])?;
            }
        }
    }
    if saved {
        r.layout = 1;
        r.addr = number((file.stream_position()? - start) / bs as u64)?;
        r.tail = indices;
    }
    Ok(())
}

pub fn pack_erofs_builtin(
    src_dir: &Path,
    out_img: &Path,
    config_dir: &Path,
    partition_name: &str,
    options: impl Into<ErofsCompressionOptions>,
    sink: &dyn ProgressSink,
) -> CkResult<ErofsSuperblockInfo> {
    let options = options.into();
    let opts = &options.base;
    if options.compression == ErofsCompression::Lz4hc {
        check(
            (1..=12).contains(&options.lz4hc_level),
            "LZ4HC level must be 1..=12",
        )?;
    }
    validate_component(partition_name)?;
    sink.check_canceled()?;
    let bs = opts.block_size as u64;
    check(
        (1024..=65536).contains(&bs) && bs.is_power_of_two(),
        "unsupported EROFS block size",
    )?;
    check(
        opts.volume_name.len() <= 16 && !opts.volume_name.contains('\0'),
        "invalid EROFS volume name",
    )?;
    let config = PackConfig::load(config_dir, partition_name)?;
    let sources = scan(src_dir, partition_name, || sink.check_canceled())?;
    let mut nodes: Vec<Record> = Vec::new();
    let mut paths = HashMap::new();
    let out_img = ck_common::to_long_path(out_img);
    let mut tmp = atomic_file(&out_img)?;
    let file = tmp.as_file_mut();
    let first = if bs <= 1024 { 2 * bs } else { bs };
    file.seek(SeekFrom::Start(first))?;
    let total = sources.len();
    check(total <= u32::MAX as usize, "too many EROFS inodes")?;
    let mut hardlinks = Hardlinks::default();
    for (pos, s) in sources.into_iter().enumerate() {
        sink.check_canceled()?;
        let idx = hardlinks.index(&s, nodes.len())?;
        let kind = s.kind();
        let parent = if let Some((key, name)) = s.key.rsplit_once('/') {
            let p: usize = *paths
                .get(key)
                .ok_or_else(|| invalid("missing parent directory"))?;
            nodes[p].children.push((name.into(), idx));
            if kind == DIR {
                nodes[p].nlink = nodes[p].nlink.saturating_add(1);
            }
            p
        } else {
            0
        };
        if idx < nodes.len() {
            nodes[idx].nlink += 1;
            continue;
        }
        let (rule, label) = config.rule(&s, idx == 0);
        let attrs = attributes(&rule, label)?;
        check(
            64 + attrs.len() <= bs as usize,
            "inline attributes exceed block",
        )?;
        let mut r = Record {
            nid: 0,
            kind,
            rule,
            attrs,
            tail: vec![],
            layout: 0,
            addr: 0,
            size: 0,
            nlink: if kind == DIR { 2 } else { 1 },
            parent,
            children: vec![],
        };
        if kind == LINK {
            let bytes = s
                .link
                .ok_or_else(|| invalid("missing symlink target"))?
                .into_bytes();
            check(
                !bytes.is_empty() && bytes.len() <= 8191 && !bytes.contains(&0),
                "invalid link target",
            )?;
            r.size = bytes.len() as u64;
            if 64 + r.attrs.len() + bytes.len() <= bs as usize {
                r.tail = bytes;
                r.layout = 2;
                r.addr = u32::MAX;
            } else {
                r.addr = number(file.stream_position()? / bs)?;
                file.write_all(&bytes)?;
                file.seek(SeekFrom::Start(align_up(
                    add(r.addr as u64 * bs, r.size)?,
                    bs,
                )))?;
            }
        } else if kind == REG {
            let mut input = File::open(&s.path)?;
            encode_file(&mut input, file, &mut r, &options, sink)?;
        }
        if kind == DIR {
            paths.insert(s.key, idx);
        }
        nodes.push(r);
        if pos % 128 == 0 {
            sink.progress(
                Some(80.0 * pos as f32 / total as f32),
                "Packing EROFS files",
            );
        }
    }
    let mut cursor = 32;
    for r in &mut nodes {
        let header = 64 + r.attrs.len() as u64;
        let prefix = header + if r.layout == 2 { r.size } else { 0 };
        if cursor % bs + prefix > bs {
            cursor = align_up(cursor, bs);
        }
        r.nid = cursor / 32;
        let body = if r.layout == 1 {
            align_up(header, 8)
        } else {
            header
        };
        cursor = align_up(add(add(cursor, body)?, r.tail.len() as u64)?, 32);
    }
    for id in 0..nodes.len() {
        if nodes[id].kind != DIR {
            continue;
        }
        sink.check_canceled()?;
        let data = directory(&nodes, id, bs as usize)?;
        let offset = file.stream_position()?;
        nodes[id].addr = number(offset / bs)?;
        nodes[id].size = data.len() as u64;
        file.write_all(&data)?;
        file.seek(SeekFrom::Start(align_up(
            add(offset, data.len() as u64)?,
            bs,
        )))?;
    }
    let meta = file.stream_position()?;
    let end = align_up(add(meta, cursor)?, bs);
    let blocks = number(end / bs)?;
    file.set_len(end)?;
    for (id, r) in nodes.iter().enumerate() {
        sink.check_canceled()?;
        let mut b = [0; 64];
        put16(&mut b, 0, 1 | (r.layout << 1));
        if !r.attrs.is_empty() {
            put16(&mut b, 2, ((r.attrs.len() - 8) / 4) as u16);
        }
        put16(&mut b, 4, r.kind | (r.rule.mode as u16 & 0xfff));
        put64(&mut b, 8, r.size);
        put32(&mut b, 16, r.addr);
        put32(&mut b, 20, id as u32 + 1);
        put32(&mut b, 24, r.rule.uid);
        put32(&mut b, 28, r.rule.gid);
        put64(&mut b, 32, opts.build_time);
        put32(&mut b, 44, r.nlink);
        let loc = meta + r.nid * 32;
        file.seek(SeekFrom::Start(loc))?;
        file.write_all(&b)?;
        file.write_all(&r.attrs)?;
        if r.layout == 1 {
            file.seek(SeekFrom::Start(align_up(
                loc + 64 + r.attrs.len() as u64,
                8,
            )))?;
        }
        file.write_all(&r.tail)?;
    }
    let mut sb = vec![0; first as usize - 1024];
    put32(&mut sb, 0, MAGIC);
    put32(&mut sb, 8, 3);
    sb[12] = bs.trailing_zeros() as u8;
    put16(&mut sb, 14, nodes[0].nid as u16);
    put64(&mut sb, 16, nodes.len() as u64);
    put64(&mut sb, 24, opts.build_time);
    put32(&mut sb, 36, blocks);
    put32(&mut sb, 40, number(meta / bs)?);
    sb[48..64].copy_from_slice(&opts.uuid);
    sb[64..64 + opts.volume_name.len()].copy_from_slice(opts.volume_name.as_bytes());
    if nodes.iter().any(|r| r.layout == 1) {
        let alg = options.algorithm();
        if alg == 0 {
            put32(&mut sb, 80, 1);
            put16(&mut sb, 84, 65535);
        } else {
            // COMPR_CFGS: bitmap followed by one length-prefixed record
            // immediately beyond the 128-byte superblock.
            put32(&mut sb, 80, 3);
            put16(&mut sb, 84, 1 << alg);
            put16(&mut sb, 128, 6);
            if alg == 2 {
                sb[130] = 15;
            } else {
                sb[131] = ZSTD_WINDOW_LOG - 10; // log2(window in KiB)
            }
        }
    }
    let sum = !crc32c::crc32c(&sb);
    put32(&mut sb, 4, sum);
    file.seek(SeekFrom::Start(1024))?;
    file.write_all(&sb)?;
    file.flush()?;
    let info = inspect_erofs(tmp.path())?;
    sink.check_canceled()?;
    commit(tmp, &out_img)?;
    sink.progress(Some(100.0), "Packed EROFS");
    Ok(info)
}
