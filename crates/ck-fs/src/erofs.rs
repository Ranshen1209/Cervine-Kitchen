//! Single-device EROFS images.
use crate::image::*;
use ck_common::{align_up, CkResult, ProgressSink};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path};
mod compression;
mod lz4hc;
mod pack;
pub use pack::{pack_erofs_builtin, ErofsCompression, ErofsCompressionOptions, ErofsPackOptions};

const MAGIC: u32 = 0xe0f5e1e2;
const XATTR_PREFIXES: u32 = 0x40;
const PLAIN_XATTR_PFX: u32 = 0x10;
const LONG_PREFIX: u8 = 0x80;
const SECURITY: u8 = 6;
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErofsSuperblockInfo {
    pub magic: u32,
    pub block_size: u32,
    pub blocks: u32,
    pub root_nid: u64,
    pub meta_blkaddr: u32,
    pub xattr_blkaddr: u32,
    pub volume_name: String,
    pub uuid: [u8; 16],
    pub build_time: u64,
    pub feature_compat: u32,
    pub feature_incompat: u32,
}
struct Erofs {
    image: Image,
    info: ErofsSuperblockInfo,
    bs: u64,
    prefixes: Vec<Vec<u8>>,
}
struct Inode {
    layout: u16,
    addr: u32,
    tail: u64,
}

fn xattr(b: &[u8], meta: &mut Meta, prefixes: &[Vec<u8>]) -> CkResult<usize> {
    let h = field(b, 0, 4)?;
    let n = h[0] as usize;
    let v = u16at(h, 2) as usize;
    let name = field(b, 4, n)?;
    let value = field(b, 4 + n, v)?;
    if h[1] & LONG_PREFIX != 0 {
        let prefix = prefixes
            .get((h[1] & !LONG_PREFIX) as usize)
            .ok_or_else(|| invalid("missing EROFS xattr prefix"))?;
        let (&base, infix) = prefix
            .split_first()
            .ok_or_else(|| invalid("empty EROFS prefix"))?;
        check(
            infix.len() + name.len() <= 255,
            "oversized EROFS xattr name",
        )?;
        if base == SECURITY {
            meta.security(&[infix, name].concat(), value)?;
        }
    } else if h[1] == SECURITY {
        meta.security(name, value)?;
    }
    Ok((4 + n + v).next_multiple_of(4))
}
impl Erofs {
    fn open(path: &Path, sink: &dyn ProgressSink) -> CkResult<Self> {
        let mut image = Image::open(path)?;
        let sb = image.read(1024, 128)?;
        check(u32at(&sb, 0) == MAGIC, "bad EROFS magic")?;
        check((9..=16).contains(&sb[12]), "invalid EROFS block size")?;
        let bs = 1u64 << sb[12];
        let mut uuid = [0; 16];
        uuid.copy_from_slice(&sb[48..64]);
        let info = ErofsSuperblockInfo {
            magic: MAGIC,
            block_size: bs as u32,
            blocks: u32at(&sb, 36),
            root_nid: u16at(&sb, 14) as u64,
            meta_blkaddr: u32at(&sb, 40),
            xattr_blkaddr: u32at(&sb, 44),
            volume_name: cstr(&sb[64..80]),
            uuid,
            build_time: add(u64at(&sb, 24), u32at(&sb, 108) as u64)?,
            feature_compat: u32at(&sb, 8),
            feature_incompat: u32at(&sb, 80),
        };
        if info.feature_incompat & !0x7f != 0 || u16at(&sb, 86) != 0 {
            return Err(unsupported("EROFS 48-bit, metabox or multiple devices"));
        }
        let len = info.blocks as u64 * bs;
        check(
            len >= 1152 && len <= image.len && info.meta_blkaddr < info.blocks,
            "invalid EROFS size",
        )?;
        image.len = len;
        if info.feature_compat & 1 != 0 {
            let mut region = image.read(
                1024,
                if bs > 1024 {
                    bs as usize - 1024
                } else {
                    bs as usize
                },
            )?;
            put32(&mut region, 4, 0);
            check(
                !crc32c::crc32c(&region) == u32at(&sb, 4),
                "EROFS superblock checksum mismatch",
            )?;
        }
        let mut fs = Self {
            image,
            info,
            bs,
            prefixes: Vec::new(),
        };
        if fs.info.feature_incompat & XATTR_PREFIXES != 0 && sb[91] != 0 {
            fs.read_prefixes(&sb, sink)?;
        }
        Ok(fs)
    }
    fn read_prefixes(&mut self, sb: &[u8], sink: &dyn ProgressSink) -> CkResult<()> {
        let count = sb[91] as usize;
        check(count <= 128, "too many EROFS xattr prefixes")?;
        let start = u64::from(u32at(sb, 92)) * 4;
        let packed = u64at(sb, 96);
        // Each 4-byte-aligned record has a u16 length, a namespace byte,
        // and up to 255 bytes of the name following that namespace.
        let max_len = count as u64 * 260;
        let (data, mut pos) = if packed != 0 && self.info.feature_compat & PLAIN_XATTR_PFX == 0 {
            let (meta, inode) = self.inode(packed)?;
            check(start < meta.size, "invalid EROFS packed prefix offset")?;
            if inode.layout == 0 {
                let offset = add(u64::from(inode.addr) * self.bs, start)?;
                (
                    self.image
                        .read(offset, max_len.min(meta.size - start) as usize)?,
                    0,
                )
            } else {
                // Bound buffered decoding in the same way as directory data.
                if meta.size > 64 * 1024 * 1024 {
                    return Err(unsupported("EROFS encoded prefix inode exceeds 64 MiB"));
                }
                let mut bytes = Vec::new();
                self.data(&inode, &meta, &mut bytes, sink)?;
                check(
                    bytes.len() as u64 == meta.size,
                    "short EROFS packed prefix inode",
                )?;
                (bytes, start as usize)
            }
        } else {
            let remaining = self
                .image
                .len
                .checked_sub(start)
                .ok_or_else(|| invalid("bad EROFS prefix offset"))?;
            (self.image.read(start, remaining.min(max_len) as usize)?, 0)
        };
        for _ in 0..count {
            let len = u16at(field(&data, pos, 2)?, 0) as usize;
            check((1..=256).contains(&len), "invalid EROFS prefix length")?;
            let record = field(&data, pos + 2, len)?;
            check(record[0] & LONG_PREFIX == 0, "nested EROFS prefix")?;
            self.prefixes.push(record.to_vec());
            pos = (pos + 2 + len).next_multiple_of(4);
        }
        Ok(())
    }
    fn attrs(&mut self, addr: u64, len: usize, meta: &mut Meta) -> CkResult<()> {
        if len == 0 {
            return Ok(());
        }
        let b = self.image.read(addr, len)?;
        let shared = b[4] as usize;
        for slot in field(&b, 12, shared * 4)?.chunks_exact(4) {
            let offset = self.info.xattr_blkaddr as u64 * self.bs + u32at(slot, 0) as u64 * 4;
            let h = self.image.read(offset, 4)?;
            let entry = self
                .image
                .read(offset, 4 + h[0] as usize + u16at(&h, 2) as usize)?;
            xattr(&entry, meta, &self.prefixes)?;
        }
        let mut p = 12 + 4 * shared;
        while p < len {
            p += xattr(&b[p..], meta, &self.prefixes)?;
        }
        check(p == len, "bad EROFS xattr alignment")
    }
    fn chunks(
        &mut self,
        i: &Inode,
        size: u64,
        out: &mut dyn Output,
        sink: &dyn ProgressSink,
    ) -> CkResult<()> {
        // Only the low half of i_u is the chunk format.
        check(i.addr & 0xffc0 == 0, "bad EROFS chunk flags")?;
        let chunk = self.bs << (i.addr & 31);
        let step = if i.addr & 32 == 0 { 4 } else { 8 };
        let mut pos = align_up(i.tail, step);
        let mut left = size;
        while left > 0 {
            sink.check_canceled()?;
            let ent = self.image.read(pos, step as usize)?;
            if step == 8 && u16at(&ent, 2) != 0 {
                return Err(unsupported("external EROFS chunk device"));
            }
            let block = u32at(&ent, step as usize - 4);
            let n = left.min(chunk);
            if block == u32::MAX {
                out.hole(n)?;
            } else {
                self.image.copy(block as u64 * self.bs, n, out, sink)?;
            }
            left -= n;
            pos = add(pos, step)?;
        }
        Ok(())
    }
}
impl Filesystem for Erofs {
    type Inode = Inode;
    fn inode(&mut self, id: u64) -> CkResult<(Meta, Inode)> {
        let off = add(self.info.meta_blkaddr as u64 * self.bs, mul(id, 32)?)?;
        let mut b = self.image.read(off, 32)?;
        let fmt = u16at(&b, 0);
        check(fmt < 32, "unsupported EROFS inode flags")?;
        let extended = fmt & 1 != 0;
        if extended {
            b = self.image.read(off, 64)?;
        }
        let mut meta = Meta {
            mode: u16at(&b, 4),
            size: if extended {
                u64at(&b, 8)
            } else {
                u32at(&b, 8) as u64
            },
            uid: if extended {
                u32at(&b, 24)
            } else {
                u16at(&b, 24) as u32
            },
            gid: if extended {
                u32at(&b, 28)
            } else {
                u16at(&b, 26) as u32
            },
            ..Meta::default()
        };
        check(
            meta.size.div_ceil(self.bs) <= u32::MAX as u64,
            "EROFS file too large",
        )?;
        let count = u16at(&b, 2) as usize;
        let len = if count == 0 { 0 } else { 8 + count * 4 };
        let attr = add(off, b.len() as u64)?;
        self.attrs(attr, len, &mut meta)?;
        Ok((
            meta,
            Inode {
                layout: (fmt >> 1) & 7,
                addr: u32at(&b, 16),
                tail: add(attr, len as u64)?,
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
        let size = meta.size;
        match i.layout {
            0 | 2 => {
                let inline = if i.layout == 2 { size % self.bs } else { 0 };
                if size > inline {
                    self.image
                        .copy(i.addr as u64 * self.bs, size - inline, out, sink)?;
                }
                if inline != 0 {
                    check(
                        i.tail % self.bs + inline <= self.bs,
                        "inline data crosses EROFS block",
                    )?;
                    self.image.copy(i.tail, inline, out, sink)?;
                }
                Ok(())
            }
            1 | 3 => self.compressed(i, size, out, sink),
            4 => self.chunks(i, size, out, sink),
            _ => Err(unsupported("EROFS inode layout")),
        }
    }
    fn entries(&self, dir: &[u8]) -> CkResult<Vec<(String, u64)>> {
        let mut entries = Vec::new();
        for b in dir.chunks(self.bs as usize) {
            let first = u16at(field(b, 0, 12)?, 8) as usize;
            check(
                first > 0 && first % 12 == 0 && first <= b.len(),
                "bad EROFS directory table",
            )?;
            for p in (0..first).step_by(12) {
                let begin = u16at(b, p + 8) as usize;
                let end = if p + 12 < first {
                    u16at(b, p + 20) as usize
                } else {
                    b.len()
                };
                check(
                    begin >= first && end > begin && end <= b.len(),
                    "bad EROFS name offset",
                )?;
                let mut name = &b[begin..end];
                if p + 12 == first {
                    if let Some(n) = name.iter().position(|&c| c == 0) {
                        name = &name[..n];
                    }
                }
                check(
                    !name.is_empty() && name.len() <= 255,
                    "bad EROFS name length",
                )?;
                entries.push((utf8(name)?.to_owned(), u64at(b, p)));
            }
        }
        Ok(entries)
    }
}
pub fn inspect_erofs(path: &Path) -> CkResult<ErofsSuperblockInfo> {
    Ok(Erofs::open(path, &ck_common::NoopSink::new())?.info)
}
pub fn extract_erofs(
    img_path: &Path,
    out_dir: &Path,
    config_dir: &Path,
    partition_name: &str,
    sink: &dyn ProgressSink,
) -> CkResult<ExtractSummary> {
    let mut fs = Erofs::open(img_path, sink)?;
    let root = fs.info.root_nid;
    let size = fs.image.len;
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
