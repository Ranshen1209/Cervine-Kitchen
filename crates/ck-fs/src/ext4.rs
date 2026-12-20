//! EXT2, EXT3 and EXT4 image access. All disk offsets are relative to the image.
use crate::image::*;
use ck_common::{CkResult, ProgressSink};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

mod pack;
pub use pack::{pack_ext4_builtin, Ext4PackOptions};
mod resize;
pub use resize::resize_ext4;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ext4SuperblockInfo {
    pub volume_name: String,
    pub last_mounted: String,
    pub block_size: u32,
    pub blocks_count: u64,
    pub inodes_count: u32,
    pub free_blocks: u64,
    pub inode_size: u16,
    pub feature_compat: u32,
    pub feature_incompat: u32,
    pub feature_ro_compat: u32,
    pub uuid: [u8; 16],
}
struct Ext {
    image: Image,
    sb: Vec<u8>,
    info: Ext4SuperblockInfo,
    bs: u64,
    first: u64,
    bpg: u64,
    ipg: u64,
    ds: usize,
}
fn wide(b: &[u8], lo: usize, hi: usize, is64: bool) -> u64 {
    u32at(b, lo) as u64 | if is64 { (u32at(b, hi) as u64) << 32 } else { 0 }
}
impl Ext {
    fn open(path: &Path) -> CkResult<Self> {
        let mut image = Image::open(path)?;
        let sb = image.read(1024, 1024)?;
        check(u16at(&sb, 56) == 0xef53, "bad EXT magic")?;
        let shift = u32at(&sb, 24);
        check(shift <= 6, "invalid EXT block size")?;
        let bs = 1024u64 << shift;
        let feature_incompat = u32at(&sb, 96);
        let is64 = feature_incompat & 0x80 != 0;
        let ds = if is64 { u16at(&sb, 254) as usize } else { 32 };
        check(
            !is64 || (ds >= 64 && ds <= bs as usize && ds.is_power_of_two()),
            "bad descriptor size",
        )?;
        let first = u32at(&sb, 20) as u64;
        let bpg = u32at(&sb, 32) as u64;
        let ipg = u32at(&sb, 40) as u64;
        let mut uuid = [0; 16];
        uuid.copy_from_slice(&sb[104..120]);
        let info = Ext4SuperblockInfo {
            volume_name: cstr(&sb[120..136]),
            last_mounted: cstr(&sb[136..200]),
            block_size: bs as u32,
            blocks_count: wide(&sb, 4, 336, is64),
            free_blocks: wide(&sb, 12, 344, is64),
            inodes_count: u32at(&sb, 0),
            inode_size: match u16at(&sb, 88) {
                0 if u32at(&sb, 76) == 0 => 128,
                n => n,
            },
            feature_compat: u32at(&sb, 92),
            feature_incompat,
            feature_ro_compat: u32at(&sb, 100),
            uuid,
        };
        check(
            info.blocks_count > first
                && info.free_blocks <= info.blocks_count
                && first <= 1
                && bpg > 0
                && ipg > 0
                && ipg <= 8 * bs
                && info.inodes_count >= 2
                && info.inode_size >= 128
                && info.inode_size.is_power_of_two()
                && info.inode_size as u64 <= bs,
            "bad EXT geometry",
        )?;
        let len = mul(info.blocks_count, bs)?;
        check(len <= image.len, "truncated EXT image")?;
        image.len = len;
        Ok(Self {
            image,
            sb,
            info,
            bs,
            first,
            bpg,
            ipg,
            ds,
        })
    }
    fn desc(&mut self, group: u64) -> CkResult<Vec<u8>> {
        check(
            group < (self.info.blocks_count - self.first).div_ceil(self.bpg),
            "group out of range",
        )?;
        if self.info.feature_incompat & 0x10 != 0 {
            return Err(unsupported("EXT meta_bg descriptors"));
        }
        self.image.read(
            add((self.first + 1) * self.bs, mul(group, self.ds as u64)?)?,
            self.ds,
        )
    }
    fn block(&mut self, addr: u64) -> CkResult<Vec<u8>> {
        check(
            addr > 0 && addr < self.info.blocks_count,
            "invalid EXT block number",
        )?;
        self.image.read(addr * self.bs, self.bs as usize)
    }
}
pub fn inspect_ext4(path: &Path) -> CkResult<Ext4SuperblockInfo> {
    Ok(Ext::open(path)?.info)
}
pub fn extract_ext4(
    img_path: &Path,
    out_dir: &Path,
    config_dir: &Path,
    partition_name: &str,
    sink: &dyn ProgressSink,
) -> CkResult<ExtractSummary> {
    let mut fs = Ext::open(img_path)?;
    let size = fs.image.len;
    extract(&mut fs, 2, size, out_dir, config_dir, partition_name, sink)
}

fn attrs(b: &[u8], mut pos: usize, meta: &mut Meta) -> CkResult<()> {
    while pos < b.len() {
        let h = field(b, pos, 4)?;
        if u32at(h, 0) == 0 {
            break;
        }
        let ent = field(b, pos, 16)?;
        let name = field(b, pos + 16, ent[0] as usize)?;
        if ent[1] == 6 && matches!(name, b"selinux" | b"capability") {
            if u32at(ent, 4) != 0 {
                return Err(unsupported("EXT external EA inode"));
            }
            let value = field(b, u16at(ent, 2) as usize, u32at(ent, 8) as usize)?;
            meta.security(name, value)?;
        }
        pos += (16 + name.len()).next_multiple_of(4);
    }
    Ok(())
}

// Walk extents in logical order. A missing pointer describes a whole sparse subtree.
struct Stream<'a> {
    fs: &'a mut Ext,
    out: &'a mut dyn Output,
    sink: &'a dyn ProgressSink,
    size: u64,
    pos: u64,
    nodes: HashSet<u64>,
}
impl Stream<'_> {
    fn run(&mut self, addr: u64, blocks: u64) -> CkResult<()> {
        let bytes = mul(blocks, self.fs.bs)?.min(self.size - self.pos);
        if bytes == 0 {
            return Ok(());
        }
        if addr == 0 {
            self.sink.check_canceled()?;
            self.out.hole(bytes)?;
        } else {
            self.fs
                .image
                .copy(mul(addr, self.fs.bs)?, bytes, self.out, self.sink)?;
        }
        self.pos += bytes;
        Ok(())
    }
    fn node(&mut self, addr: u64) -> CkResult<Vec<u8>> {
        self.sink.check_canceled()?;
        check(self.nodes.insert(addr), "repeated EXT tree node")?;
        self.fs.block(addr)
    }
    fn indirect(&mut self, addr: u64, depth: u32) -> CkResult<()> {
        if self.pos == self.size {
            return Ok(());
        }
        if depth == 0 || addr == 0 {
            return self.run(addr, (self.fs.bs / 4).pow(depth));
        }
        let b = self.node(addr)?;
        for p in b.chunks_exact(4) {
            if self.pos == self.size {
                break;
            }
            self.indirect(u32at(p, 0) as u64, depth - 1)?;
        }
        Ok(())
    }
    fn extents(&mut self, b: &[u8], depth: u16) -> CkResult<()> {
        let n = u16at(b, 2) as usize;
        check(
            depth <= 5
                && u16at(b, 0) == 0xf30a
                && u16at(b, 6) == depth
                && n <= u16at(b, 4) as usize
                && (n + 1) * 12 <= b.len(),
            "invalid EXT extent header",
        )?;
        for ent in b[12..(n + 1) * 12].chunks_exact(12) {
            let start = u32at(ent, 0) as u64 * self.fs.bs;
            if start >= self.size {
                break;
            }
            if depth != 0 {
                let addr = u32at(ent, 4) as u64 | ((u16at(ent, 8) as u64) << 32);
                let child = self.node(addr)?;
                self.extents(&child, depth - 1)?;
            } else {
                check(start >= self.pos, "overlapping EXT extents")?;
                self.run(0, (start - self.pos) / self.fs.bs)?;
                let len = u16at(ent, 4);
                check(len != 0, "empty EXT extent")?;
                let addr = u32at(ent, 8) as u64 | ((u16at(ent, 6) as u64) << 32);
                let count = if len > 32768 { len - 32768 } else { len } as u64;
                check(
                    addr > 0 && add(addr, count)? <= self.fs.info.blocks_count,
                    "extent outside image",
                )?;
                self.run(if len > 32768 { 0 } else { addr }, count)?;
            }
        }
        Ok(())
    }
}
impl Filesystem for Ext {
    type Inode = Vec<u8>;
    fn inode(&mut self, id: u64) -> CkResult<(Meta, Vec<u8>)> {
        check(
            (1..=self.info.inodes_count as u64).contains(&id),
            "invalid EXT inode",
        )?;
        let gd = self.desc((id - 1) / self.ipg)?;
        let table = wide(&gd, 8, 40, self.ds >= 64);
        check(table > 0, "missing EXT inode table")?;
        let len = self.info.inode_size as usize;
        let off = add(mul(table, self.bs)?, ((id - 1) % self.ipg) * len as u64)?;
        let b = self.image.read(off, len)?;
        let mode = u16at(&b, 0);
        let mut meta = Meta {
            mode,
            uid: u16at(&b, 2) as u32 | ((u16at(&b, 120) as u32) << 16),
            gid: u16at(&b, 24) as u32 | ((u16at(&b, 122) as u32) << 16),
            size: wide(
                &b,
                4,
                108,
                mode & 0xf000 == REG
                    || (mode & 0xf000 == DIR && self.info.feature_incompat & 0x4000 != 0),
            ),
            ..Meta::default()
        };
        check(
            meta.size.div_ceil(self.bs) <= 1 << 32,
            "EXT inode size overflow",
        )?;
        if len > 128 {
            let offset = 128 + u16at(&b, 128) as usize;
            check(offset <= len, "invalid EXT extra inode size")?;
            if offset + 4 <= len && u32at(&b, offset) == 0xea020000 {
                attrs(&b[offset + 4..], 0, &mut meta)?;
            }
        }
        let ea = u32at(&b, 104) as u64
            | if self.ds >= 64 {
                (u16at(&b, 118) as u64) << 32
            } else {
                0
            };
        if ea != 0 {
            let raw = self.block(ea)?;
            check(u32at(&raw, 0) == 0xea020000, "bad EXT xattr block")?;
            attrs(&raw, 32, &mut meta)?;
        }
        Ok((meta, b))
    }
    fn data(
        &mut self,
        b: &Vec<u8>,
        meta: &Meta,
        out: &mut dyn Output,
        sink: &dyn ProgressSink,
    ) -> CkResult<()> {
        let flags = u32at(b, 32);
        if flags & (0x10000000 | 0x800) != 0 {
            return Err(unsupported("EXT inline data or encrypted inode"));
        }
        let p = &b[40..100];
        if meta.mode & 0xf000 == LINK
            && meta.size <= 60
            && flags & 0x80000 == 0
            && (u32at(b, 28) == 0
                || (u32at(b, 104) != 0 && u32at(b, 28) == self.info.block_size / 512))
        {
            out.write_all(&p[..meta.size as usize])?;
            return Ok(());
        }
        let mut s = Stream {
            fs: self,
            out,
            sink,
            size: meta.size,
            pos: 0,
            nodes: HashSet::new(),
        };
        if flags & 0x80000 != 0 {
            s.extents(p, u16at(p, 6))?;
            s.run(0, (s.size - s.pos).div_ceil(s.fs.bs))?;
        } else {
            for (i, entry) in p.chunks_exact(4).enumerate() {
                s.indirect(u32at(entry, 0) as u64, i.saturating_sub(11) as u32)?;
            }
        }
        check(s.pos == s.size, "short EXT block map")
    }
    fn entries(&self, dir: &[u8]) -> CkResult<Vec<(String, u64)>> {
        let mut entries = Vec::new();
        for block in dir.chunks(self.bs as usize) {
            let mut pos = 0;
            while pos < block.len() {
                let h = field(block, pos, 8)?;
                let id = u32at(h, 0);
                let mut len = u16at(h, 4) as usize;
                if self.bs == 65536 && (len == 0 || len == 65535) {
                    len = 65536
                }
                check(len >= 8 && len % 4 == 0, "bad EXT directory record")?;
                let record = field(block, pos, len)?;
                if id != 0 {
                    let name = utf8(field(record, 8, h[6] as usize)?)?;
                    entries.push((name.to_owned(), id as u64));
                }
                pos += len;
            }
        }
        Ok(entries)
    }
}
