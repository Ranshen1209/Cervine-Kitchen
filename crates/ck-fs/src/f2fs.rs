//! Read-only, single-device F2FS checkpoint snapshots. Node lookups always
//! consult the active hot-data NAT journal before the paired NAT segments.
use crate::image::*;
use ck_common::{CkResult, ProgressSink};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const MAGIC: u32 = 0xf2f52010;
const BS: usize = 4096;
const FOOTER: usize = BS - 24;
const NIDS: usize = FOOTER - 5 * 4;
const ADDRS: usize = 360;
const INLINE_XATTR: u8 = 1;
const INLINE_DATA: u8 = 2;
const INLINE_DENTRY: u8 = 4;
const EXTRA_ATTR: u8 = 0x20;
const F2FS_COMPR_FL: u32 = 0x0000_0004;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct F2fsSuperblockInfo {
    pub magic: u32,
    pub major_version: u16,
    pub minor_version: u16,
    pub block_size: u32,
    pub block_count: u64,
    pub segment_count: u32,
    pub volume_name: String,
    pub uuid: [u8; 16],
    pub feature_flags: u32,
    pub readonly: bool,
}

// F2FS uses reflected IEEE CRC-32 seeded with its magic and no final xor.
fn checksum(mut crc: u32, bytes: &[u8]) -> u32 {
    for &v in bytes {
        crc ^= v as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    crc
}

struct Super {
    info: F2fsSuperblockInfo,
    root: u32,
    cp: u64,
    payload: u64,
    segment: u64,
    nat: u64,
    nat_blocks: u64,
    main: u64,
}
impl Super {
    fn read(image: &mut Image, offset: u64) -> CkResult<Self> {
        let sb = image.read(offset, 3072)?;
        check(u32at(&sb, 0) == MAGIC, "bad F2FS magic")?;
        if u32at(&sb, 16) != 12 {
            return Err(unsupported("F2FS requires 4 KiB blocks"));
        }
        let shift = u32at(&sb, 20);
        check((1..=9).contains(&shift), "invalid F2FS segment size")?;
        let segment = 1u64 << shift;
        let feature_flags = u32at(&sb, 2180);
        if feature_flags & 0x800 != 0 {
            check(
                u32at(&sb, 32) == 3068 && checksum(MAGIC, &sb[..3068]) == u32at(&sb, 3068),
                "bad F2FS superblock checksum",
            )?;
        }
        let block_count = u64at(&sb, 36);
        let segment_count = u32at(&sb, 48);
        let cp = u32at(&sb, 76) as u64;
        let nat = u32at(&sb, 84) as u64;
        let main = u32at(&sb, 92) as u64;
        let nat_segments = u32at(&sb, 60) as u64;
        let root = u32at(&sb, 96);
        let payload = u32at(&sb, 1664) as u64;
        check(
            block_count <= image.len / BS as u64
                && segment_count > 0
                && root > 0
                && cp >= 2
                && cp + 2 * segment <= nat
                && nat_segments > 0
                && nat_segments % 2 == 0
                && nat + nat_segments * segment <= main
                && main < block_count
                && payload < segment,
            "bad F2FS geometry or truncated image",
        )?;
        let mut uuid = [0; 16];
        uuid.copy_from_slice(&sb[108..124]);
        let name = sb[124..1148]
            .chunks_exact(2)
            .map(|b| u16at(b, 0))
            .take_while(|&u| u != 0)
            .collect::<Vec<_>>();
        let info = F2fsSuperblockInfo {
            magic: MAGIC,
            major_version: u16at(&sb, 4),
            minor_version: u16at(&sb, 6),
            block_size: BS as u32,
            block_count,
            segment_count,
            volume_name: String::from_utf16_lossy(&name),
            uuid,
            feature_flags,
            readonly: feature_flags & 0x4000 != 0,
        };
        Ok(Self {
            info,
            root,
            cp,
            payload,
            segment,
            nat,
            nat_blocks: nat_segments / 2 * segment,
            main,
        })
    }
    fn open(image: &mut Image) -> CkResult<Self> {
        let sb = Self::read(image, 1024)
            .or_else(|first| Self::read(image, 1024 + BS as u64).map_err(|_| first))?;
        image.len = sb.info.block_count * BS as u64;
        Ok(sb)
    }
}

pub fn inspect_f2fs(path: &Path) -> CkResult<F2fsSuperblockInfo> {
    Ok(Super::open(&mut Image::open(path)?)?.info)
}

struct Checkpoint {
    version: u64,
    bitmap: Vec<u8>,
    journal: HashMap<u32, (u32, u32)>,
}
fn block(image: &mut Image, addr: u64) -> CkResult<Vec<u8>> {
    image.read(mul(addr, BS as u64)?, BS)
}
fn checkpoint_header(image: &mut Image, addr: u64) -> CkResult<Vec<u8>> {
    let b = block(image, addr)?;
    let pos = u32at(&b, 164) as usize;
    check(
        (192..=BS - 4).contains(&pos),
        "bad F2FS checkpoint checksum offset",
    )?;
    let crc = checksum(checksum(MAGIC, &b[..pos]), &b[pos + 4..]);
    check(crc == u32at(&b, pos), "bad F2FS checkpoint checksum")?;
    Ok(b)
}
impl Checkpoint {
    fn read(image: &mut Image, sb: &Super, addr: u64) -> CkResult<Self> {
        let cp = checkpoint_header(image, addr)?;
        let version = u64at(&cp, 0);
        let flags = u32at(&cp, 132);
        let count = u32at(&cp, 136) as u64;
        let sum = u32at(&cp, 140) as u64;
        check(
            count <= sb.segment && count >= 3 && sum > sb.payload && sum < count - 1,
            "invalid F2FS checkpoint layout",
        )?;
        let last = checkpoint_header(image, addr + count - 1)?;
        check(u64at(&last, 0) == version, "incomplete F2FS checkpoint")?;
        // Large bitmaps follow an early checksum. With cp_payload the SIT
        // bitmap is moved out of the first block, leaving NAT at offset 192.
        let offset = if flags & 0x400 != 0 {
            196
        } else if sb.payload > 0 {
            192
        } else {
            192 + u32at(&cp, 156) as u64
        };
        let len = u32at(&cp, 160) as u64;
        check(
            len == sb.nat_blocks.div_ceil(8) && offset + len <= (1 + sb.payload) * BS as u64,
            "bad F2FS NAT bitmap size",
        )?;
        let bitmap = image.read(addr * BS as u64 + offset, len as usize)?;
        // Compact summaries put both journals first. A normal hot data
        // summary stores the journal after its 512 seven-byte entries.
        let summary = block(image, addr + sum)?;
        let start = if flags & 4 != 0 { 0 } else { 512 * 7 };
        let journal_bytes = field(&summary, start, BS - 512 * 7 - 5)?;
        let n = u16at(journal_bytes, 0) as usize;
        let mut journal = HashMap::new();
        for record in field(journal_bytes, 2, n * 13)?.chunks_exact(13) {
            let prev = journal.insert(u32at(record, 0), (u32at(record, 5), u32at(record, 9)));
            check(prev.is_none(), "duplicate F2FS NAT journal entry")?;
        }
        Ok(Self {
            version,
            bitmap,
            journal,
        })
    }
    fn active(image: &mut Image, sb: &Super) -> CkResult<Self> {
        let a = Self::read(image, sb, sb.cp);
        let b = Self::read(image, sb, sb.cp + sb.segment);
        match (a, b) {
            (Ok(a), Ok(b)) if b.version.wrapping_sub(a.version) as i64 > 0 => Ok(b),
            (Ok(a), _) => Ok(a),
            (_, Ok(b)) => Ok(b),
            (Err(e), Err(_)) => Err(e),
        }
    }
}

struct F2fs {
    image: Image,
    sb: Super,
    cp: Checkpoint,
    cached_nat: Option<(u64, Vec<u8>)>,
}

impl F2fs {
    fn node(&mut self, nid: u32, owner: u32) -> CkResult<Vec<u8>> {
        const PER_BLOCK: u64 = BS as u64 / 9;
        let index = nid as u64 / PER_BLOCK;
        check(
            nid != 0 && index < self.sb.nat_blocks,
            "invalid F2FS node id",
        )?;
        let (ino, addr) = if let Some(&entry) = self.cp.journal.get(&nid) {
            entry
        } else {
            let alternate = self.cp.bitmap[(index / 8) as usize] & (0x80 >> (index % 8)) != 0;
            let seg = self.sb.segment;
            let addr = self.sb.nat + (index / seg * 2 + u64::from(alternate)) * seg + index % seg;
            if self.cached_nat.as_ref().is_none_or(|(old, _)| *old != addr) {
                self.cached_nat = Some((addr, block(&mut self.image, addr)?));
            }
            let (_, bytes) = self
                .cached_nat
                .as_ref()
                .ok_or_else(|| invalid("missing F2FS NAT"))?;
            let p = (nid as u64 % PER_BLOCK) as usize * 9;
            (u32at(bytes, p + 1), u32at(bytes, p + 5))
        };
        check(
            ino == owner && addr as u64 >= self.sb.main,
            "bad F2FS NAT mapping",
        )?;
        let b = block(&mut self.image, addr as u64)?;
        check(
            u32at(&b, FOOTER) == nid && u32at(&b, FOOTER + 4) == owner,
            "F2FS node footer mismatch",
        )?;
        Ok(b)
    }
}

fn xattrs(bytes: &[u8], meta: &mut Meta) -> CkResult<()> {
    if bytes.is_empty() || bytes.iter().all(|&v| v == 0) {
        return Ok(());
    }
    check(
        u32at(field(bytes, 0, 24)?, 0) == 0xf2f52011,
        "bad F2FS xattr header",
    )?;
    let mut pos = 24;
    while pos < bytes.len() {
        let entry = field(bytes, pos, 4)?;
        if u32at(entry, 0) == 0 {
            break;
        }
        let name = field(bytes, pos + 4, entry[1] as usize)?;
        let value = field(bytes, pos + 4 + name.len(), u16at(entry, 2) as usize)?;
        if entry[0] == 6 {
            meta.security(name, value)?;
        }
        pos += (4 + name.len() + value.len()).next_multiple_of(4);
    }
    Ok(())
}

struct Inode {
    id: u32,
    bytes: Vec<u8>,
    start: usize,
    end: usize,
}
struct Stream<'a> {
    fs: &'a mut F2fs,
    owner: u32,
    remaining: u64,
    out: &'a mut dyn Output,
    sink: &'a dyn ProgressSink,
    seen: HashSet<u32>,
}
impl Stream<'_> {
    fn pointer(&mut self, value: u32, depth: u32) -> CkResult<()> {
        if self.remaining == 0 {
            return Ok(());
        }
        self.sink.check_canceled()?;
        if value == 0 || (depth == 0 && value == u32::MAX) {
            let bytes = (BS as u64 * (FOOTER as u64 / 4).pow(depth)).min(self.remaining);
            self.out.hole(bytes)?;
            self.remaining -= bytes;
        } else if depth == 0 {
            if value == u32::MAX - 1 {
                return Err(unsupported("F2FS compressed clusters"));
            }
            check(
                value as u64 >= self.fs.sb.main,
                "F2FS data block points into metadata",
            )?;
            let bytes = self.remaining.min(BS as u64);
            self.fs
                .image
                .copy(value as u64 * BS as u64, bytes, self.out, self.sink)?;
            self.remaining -= bytes;
        } else {
            check(self.seen.insert(value), "repeated F2FS node")?;
            let child = self.fs.node(value, self.owner)?;
            self.pointers(&child[..FOOTER], depth - 1)?;
        }
        Ok(())
    }
    fn pointers(&mut self, data: &[u8], depth: u32) -> CkResult<()> {
        for ptr in data.chunks_exact(4) {
            if self.remaining == 0 {
                break;
            }
            self.pointer(u32at(ptr, 0), depth)?;
        }
        Ok(())
    }
}

impl Filesystem for F2fs {
    type Inode = Inode;
    fn inode(&mut self, id: u64) -> CkResult<(Meta, Inode)> {
        let id = u32::try_from(id).map_err(|_| invalid("invalid F2FS inode"))?;
        let b = self.node(id, id)?;
        if b[2] & 4 != 0 {
            return Err(unsupported("encrypted F2FS inode"));
        }
        let flags = b[3];
        let extra = if flags & EXTRA_ATTR != 0 {
            u16at(&b, ADDRS) as usize
        } else {
            0
        };
        // Even clusters without COMPRESS_ADDR use cluster-aligned node
        // capacities. A directory's compression flag is only an inheritance hint.
        if u16at(&b, 0) & 0xf000 == REG
            && (u32at(&b, 80) & F2FS_COMPR_FL != 0 || (extra >= 32 && u64at(&b, ADDRS + 24) != 0))
        {
            return Err(unsupported("compressed F2FS file"));
        }
        let reserved = if self.sb.info.feature_flags & 0x40 != 0 {
            check(extra >= 4, "missing F2FS inline xattr size")?;
            u16at(&b, ADDRS + 2) as usize * 4
        } else if flags & (INLINE_XATTR | INLINE_DENTRY) != 0 {
            200
        } else {
            0
        };
        let start = ADDRS + extra;
        check(
            extra % 4 == 0 && start + 4 + reserved <= NIDS,
            "invalid F2FS inline layout",
        )?;
        let end = NIDS - reserved;
        let mut meta = Meta {
            mode: u16at(&b, 0),
            uid: u32at(&b, 4),
            gid: u32at(&b, 8),
            size: u64at(&b, 16),
            ..Meta::default()
        };
        let mut attrs = if flags & INLINE_XATTR != 0 {
            b[end..NIDS].to_vec()
        } else {
            Vec::new()
        };
        let xnid = u32at(&b, 76);
        if xnid != 0 {
            check(xnid != id, "self-referencing F2FS xattr node")?;
            attrs.extend_from_slice(&self.node(xnid, id)?[..FOOTER]);
        }
        xattrs(&attrs, &mut meta)?;
        let dir = meta.mode & 0xf000 == DIR;
        if flags & INLINE_DENTRY != 0 {
            check(
                dir && flags & INLINE_DATA == 0,
                "invalid inline F2FS directory",
            )?;
            // Directory slot positions are a function of capacity, not i_size.
            meta.size = (end - start - 4) as u64;
        } else if flags & INLINE_DATA != 0 {
            check(
                !dir && meta.size <= (end - start - 4) as u64,
                "oversized F2FS inline data",
            )?;
        } else if dir {
            check(meta.size % BS as u64 == 0, "unaligned F2FS directory")?;
        }
        Ok((
            meta,
            Inode {
                id,
                bytes: b,
                start,
                end,
            },
        ))
    }
    fn data(
        &mut self,
        i: &Inode,
        meta: &Meta,
        out: &mut dyn Output,
        sink: &dyn ProgressSink,
    ) -> CkResult<()> {
        if i.bytes[3] & (INLINE_DATA | INLINE_DENTRY) != 0 {
            out.write_all(field(&i.bytes, i.start + 4, meta.size as usize)?)?;
            return Ok(());
        }
        let fanout = FOOTER as u64 / 4;
        let capacity =
            (i.end - i.start) as u64 / 4 + 2 * fanout + 2 * fanout.pow(2) + fanout.pow(3);
        check(
            meta.size.div_ceil(BS as u64) <= capacity,
            "oversized F2FS file",
        )?;
        let mut stream = Stream {
            fs: self,
            owner: i.id,
            remaining: meta.size,
            out,
            sink,
            seen: HashSet::from([i.id]),
        };
        stream.pointers(&i.bytes[i.start..i.end], 0)?;
        for (j, depth) in [1, 1, 2, 2, 3].into_iter().enumerate() {
            stream.pointer(u32at(&i.bytes, NIDS + j * 4), depth)?;
        }
        check(stream.remaining == 0, "oversized F2FS file")
    }
    fn entries(&self, dir: &[u8]) -> CkResult<Vec<(String, u64)>> {
        let mut result = Vec::new();
        for b in dir.chunks(BS) {
            // One bitmap bit, an 11-byte dentry and an 8-byte fragment
            // of the name per slot. Reserved bytes follow the bitmap.
            let slots = b.len() * 8 / (19 * 8 + 1);
            let entries = b.len() - slots * 19;
            let names = entries + slots * 11;
            let used = |i: usize| b[i / 8] & (1 << (i % 8)) != 0;
            let mut i = 0;
            while i < slots {
                if !used(i) {
                    i += 1;
                    continue;
                }
                let p = entries + i * 11;
                let nid = u32at(b, p + 4);
                let len = u16at(b, p + 8) as usize;
                let next = i + len.div_ceil(8);
                check(
                    nid != 0 && (1..=255).contains(&len) && next <= slots && (i..next).all(used),
                    "invalid F2FS dentry",
                )?;
                let name = utf8(field(b, names + i * 8, len)?)?;
                result.push((name.to_owned(), nid as u64));
                i = next;
            }
        }
        Ok(result)
    }
}

pub fn extract_f2fs(
    img_path: &Path,
    out_dir: &Path,
    config_dir: &Path,
    partition_name: &str,
    sink: &dyn ProgressSink,
) -> CkResult<ExtractSummary> {
    sink.check_canceled()?;
    let mut image = Image::open(img_path)?;
    let sb = Super::open(&mut image)?;
    let cp = Checkpoint::active(&mut image, &sb)?;
    let root = sb.root as u64;
    let size = image.len;
    let mut fs = F2fs {
        image,
        sb,
        cp,
        cached_nat: None,
    };
    extract(
        &mut fs,
        root,
        size,
        out_dir,
        config_dir,
        partition_name,
        sink,
    )
}

#[cfg(test)]
mod tests;
