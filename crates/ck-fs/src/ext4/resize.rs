//! Transactional tail resize. No allocated file blocks are relocated.
use super::*;
use crc32c::{crc32c, crc32c_append};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
};

fn crc(seed: u32, b: &[u8]) -> u32 {
    !crc32c_append(!seed, b)
}
fn crc16(mut seed: u16, b: &[u8]) -> u16 {
    for v in b {
        seed ^= *v as u16;
        for _ in 0..8 {
            seed = if seed & 1 != 0 {
                (seed >> 1) ^ 0xa001
            } else {
                seed >> 1
            };
        }
    }
    seed
}
fn put_wide(b: &mut [u8], lo: usize, hi: usize, value: u64) {
    put32(b, lo, value as u32);
    if b.len() >= 64 {
        put32(b, hi, (value >> 32) as u32);
    }
}
fn count(b: &[u8], lo: usize, hi: usize) -> u64 {
    u16at(b, lo) as u64
        | if b.len() >= 64 {
            (u16at(b, hi) as u64) << 16
        } else {
            0
        }
}
fn set_count(b: &mut [u8], lo: usize, hi: usize, n: u64) -> CkResult<()> {
    check(n <= 65535 || b.len() >= 64, "EXT group counter overflow")?;
    put16(b, lo, n as u16);
    if b.len() >= 64 {
        put16(b, hi, (n >> 16) as u16);
    }
    Ok(())
}
fn mark(b: &mut [u8], bit: u64, used: bool) {
    let v = &mut b[(bit / 8) as usize];
    let mask = 1 << (bit % 8);
    if used {
        *v |= mask
    } else {
        *v &= !mask
    }
}
fn used(b: &[u8], bit: u64) -> bool {
    b[(bit / 8) as usize] & (1 << (bit % 8)) != 0
}
pub(super) fn write_at(f: &mut fs::File, pos: u64, data: &[u8]) -> CkResult<()> {
    f.seek(SeekFrom::Start(pos))?;
    f.write_all(data)?;
    Ok(())
}

pub(super) fn sparse_backup(g: u64) -> bool {
    if g <= 1 {
        return true;
    }
    [3, 5, 7].iter().any(|base| {
        let mut n = g;
        while n % base == 0 {
            n /= base
        }
        n == 1
    })
}

pub(super) fn group_crc(uuid: &[u8; 16], group: u32, gd: &[u8]) -> u16 {
    let seed = crc16(crc16(0xffff, uuid), &group.to_le_bytes());
    crc16(crc16(seed, &gd[..30]), &gd[32..])
}

const SPARSE_SUPER2: u32 = 0x0200;

impl Ext {
    fn backup_groups(&self) -> [u32; 2] {
        [u32at(&self.sb, 588), u32at(&self.sb, 592)]
    }
    fn backup(&self, g: u64) -> bool {
        if g == 0 {
            return true;
        }
        if self.info.feature_compat & SPARSE_SUPER2 != 0 {
            return self.backup_groups().contains(&(g as u32));
        }
        if self.info.feature_ro_compat & 1 == 0 || g == 1 {
            return true;
        }
        sparse_backup(g)
    }
    fn csum(&self) -> bool {
        self.info.feature_ro_compat & 0x400 != 0
    }
    fn seed(&self) -> u32 {
        if self.info.feature_incompat & 0x2000 != 0 {
            u32at(&self.sb, 624)
        } else {
            !crc32c(&self.info.uuid)
        }
    }
    fn gd_sum(&self, g: u64, gd: &[u8]) -> u16 {
        let nr = (g as u32).to_le_bytes();
        if self.csum() {
            let seed = crc(crc(self.seed(), &nr), &gd[..30]);
            crc(crc(seed, &[0, 0]), &gd[32..]) as u16
        } else if self.info.feature_ro_compat & 0x10 != 0 {
            group_crc(&self.info.uuid, g as u32, gd)
        } else {
            0
        }
    }
    fn bitmap_sum(&self, b: &[u8], inode: bool) -> u32 {
        let bits = if inode { self.ipg } else { self.bpg };
        crc(self.seed(), &b[..bits.div_ceil(8) as usize])
    }
    fn save_bitmap(
        &self,
        file: &mut fs::File,
        gd: &mut [u8],
        b: &[u8],
        inode: bool,
    ) -> CkResult<()> {
        let i = usize::from(inode);
        if self.csum() {
            let sum = self.bitmap_sum(b, inode);
            put16(gd, 24 + 2 * i, sum as u16);
            if self.ds >= 64 {
                put16(gd, 56 + 2 * i, (sum >> 16) as u16);
            }
        }
        write_at(
            file,
            wide(gd, 4 * i, 32 + 4 * i, self.ds >= 64) * self.bs,
            b,
        )
    }
    fn update_resize_inode(
        &mut self,
        file: &mut fs::File,
        groups: &[Vec<u8>],
        old: u64,
        new: u64,
        reserved: u64,
        gdt: u64,
    ) -> CkResult<()> {
        if old == new || reserved == 0 || self.info.feature_compat & 0x10 == 0 {
            return Ok(());
        }
        let before = (1..old).filter(|g| self.backup(*g)).collect::<Vec<_>>();
        let after = (1..new).filter(|g| self.backup(*g)).collect::<Vec<_>>();
        if before == after {
            return Ok(());
        }
        check(
            before.len().max(after.len()) <= self.bs as usize / 4,
            "resize inode index capacity",
        )?;
        let offset =
            wide(&groups[0], 8, 40, self.ds >= 64) * self.bs + 6 * self.info.inode_size as u64;
        let mut inode = self.image.read(offset, self.info.inode_size as usize)?;
        check(
            u16at(&inode, 0) & 0xf000 == REG && u32at(&inode, 32) & 0x80000 == 0 && self.ipg >= 7,
            "invalid resize inode",
        )?;
        let ptr = self.block(u32at(&inode, 92) as u64)?;
        for i in 0..reserved {
            let addr = self.first + 1 + gdt + i;
            check(
                u32at(&ptr, ((gdt + i) % (self.bs / 4) * 4) as usize) as u64 == addr,
                "unexpected reserved GDT mapping",
            )?;
            let mut block = self.block(addr)?;
            for (j, g) in before.iter().enumerate() {
                check(
                    u32at(&block, j * 4) as u64 == g * self.bpg + addr,
                    "invalid backup GDT mapping",
                )?;
            }
            block.fill(0);
            for (j, g) in after.iter().enumerate() {
                let p = u32::try_from(g * self.bpg + addr)
                    .map_err(|_| unsupported("reserved GDT address overflow"))?;
                put32(&mut block, j * 4, p);
            }
            write_at(file, addr * self.bs, &block)?;
        }
        let sectors = (1 + reserved * (1 + after.len() as u64)) * (self.bs / 512);
        check(sectors <= u32::MAX as u64, "resize inode sector count")?;
        put32(&mut inode, 28, sectors as u32);
        if self.csum() {
            let seed = crc(crc(self.seed(), &7u32.to_le_bytes()), &inode[100..104]);
            let hi = inode.len() >= 132 && u16at(&inode, 128) >= 4;
            put16(&mut inode, 124, 0);
            if hi {
                put16(&mut inode, 130, 0);
            }
            let sum = crc(seed, &inode);
            put16(&mut inode, 124, sum as u16);
            if hi {
                put16(&mut inode, 130, (sum >> 16) as u16);
            }
        }
        write_at(file, offset, &inode)
    }
}

/// Resize a clean raw filesystem, rounding down to a whole block. Rejects
/// relocation, descriptor-table growth and incompatible geometry before commit.
pub fn resize_ext4(img_path: &Path, new_size_bytes: u64, sink: &dyn ProgressSink) -> CkResult<u64> {
    sink.check_canceled()?;
    check(
        fs::symlink_metadata(img_path)?.is_file(),
        "resize requires a regular image file",
    )?;
    let mut fs = Ext::open(img_path)?;
    let bs = fs.bs;
    let old = fs.info.blocks_count;
    let new = new_size_bytes / bs;
    let is64 = fs.ds >= 64;
    check(
        fs.image.file.metadata()?.len() == fs.image.len,
        "unexpected trailing image data",
    )?;
    check(
        u16at(&fs.sb, 58) == 1 && fs.info.feature_incompat & 4 == 0,
        "EXT filesystem requires fsck",
    )?;
    if fs.info.feature_incompat & (0x10 | 0x100 | 0x10000) != 0
        || fs.info.feature_ro_compat & (0x200 | 0x800 | 0x1000 | 0x8000) != 0
    {
        return Err(unsupported("unsupported EXT resize features"));
    }
    check(
        fs.first == u64::from(bs == 1024) && fs.bpg <= bs * 8 && fs.bpg % 8 == 0 && fs.ipg % 8 == 0,
        "bad resize geometry",
    )?;
    check(
        new > fs.first + 1 && new <= i64::MAX as u64 / bs && (is64 || new <= u32::MAX as u64),
        "invalid target size",
    )?;
    check(
        !fs.csum() || u32at(&fs.sb, 1020) == !crc32c(&fs.sb[..1020]),
        "bad EXT superblock checksum",
    )?;
    if new == old {
        return Ok(new * bs);
    }
    let old_n = (old - fs.first).div_ceil(fs.bpg);
    let new_n = (new - fs.first).div_ceil(fs.bpg);
    if old_n != new_n && fs.info.feature_compat & SPARSE_SUPER2 != 0 {
        let backups = fs.backup_groups();
        // Growing past the first two groups can create a backup, or move
        // an existing second backup to the new last group.
        if backups.iter().any(|&g| u64::from(g) >= new_n)
            || (new_n > old_n && (old_n < 3 || backups[1] != 0))
        {
            return Err(unsupported("EXT sparse_super2 backup relocation"));
        }
    }
    let gdt = mul(old_n, fs.ds as u64)?.div_ceil(bs);
    check(
        gdt == mul(new_n, fs.ds as u64)?.div_ceil(bs),
        "resize would change GDT allocation",
    )?;
    check(
        mul(new_n.max(old_n), fs.ipg)? <= u32::MAX as u64
            && old_n * fs.ipg == fs.info.inodes_count as u64,
        "invalid EXT inode counts",
    )?;
    check(gdt * bs <= 128 * 1024 * 1024, "descriptor table too large")?;
    let reserved = u16at(&fs.sb, 206) as u64;
    let itb = (fs.ipg * fs.info.inode_size as u64).div_ceil(bs);
    let mut groups = Vec::new();
    let mut free = 0u64;
    let mut ifree = 0u64;
    let mut ranges = Vec::new();
    for g in 0..old_n {
        sink.check_canceled()?;
        let gd = fs.desc(g)?;
        let start = fs.first + g * fs.bpg;
        let end = (start + fs.bpg).min(old);
        check(
            u16at(&gd, 30) == fs.gd_sum(g, &gd),
            "bad group descriptor checksum",
        )?;
        let bgfree = count(&gd, 12, 44);
        let bgifree = count(&gd, 14, 46);
        check(
            bgfree <= end - start && bgifree <= fs.ipg,
            "invalid group counters",
        )?;
        free += bgfree;
        ifree += bgifree;
        let limit = if g < new_n { old.min(new) } else { old };
        let prefix = if fs.backup(g) { 1 + gdt + reserved } else { 0 };
        if prefix > 0 {
            check(
                start + prefix <= limit.min(end),
                "backup would be truncated",
            )?;
            ranges.push((start, start + prefix));
        }
        for (lo, hi, len) in [(0, 32, 1), (4, 36, 1), (8, 40, itb)] {
            let addr = wide(&gd, lo, hi, is64);
            check(
                addr > 0 && add(addr, len)? <= limit,
                "metadata outside retained image",
            )?;
            if g >= new_n {
                let expected = start + prefix + (lo / 4) as u64;
                check(
                    addr == expected,
                    "removing this group would require metadata relocation",
                )?;
            }
            ranges.push((addr, addr + len));
        }
        if g >= new_n {
            check(
                bgifree == fs.ipg
                    && count(&gd, 16, 48) == 0
                    && bgfree + prefix + 2 + itb == end - start,
                "nonempty group would be removed",
            )?;
            let flags = u16at(&gd, 18);
            if flags & 2 == 0 {
                let b = fs.block(wide(&gd, 0, 32, is64))?;
                check(
                    (0..end - start).all(|i| used(&b, i) == (i < prefix + 2 + itb)),
                    "allocated blocks in removed group",
                )?;
            }
            if flags & 1 == 0 {
                let b = fs.block(wide(&gd, 4, 36, is64))?;
                check(
                    (0..fs.ipg).all(|i| !used(&b, i)),
                    "allocated inodes in removed group",
                )?;
            }
        } else {
            groups.push(gd)
        }
    }
    ranges.sort_unstable();
    check(
        ranges.windows(2).all(|w| w[0].1 <= w[1].0),
        "overlapping EXT metadata",
    )?;
    check(
        free == fs.info.free_blocks && ifree == u32at(&fs.sb, 16) as u64,
        "inconsistent EXT free counts",
    )?;

    let mut tmp = atomic_file(img_path)?;
    let file = tmp.as_file_mut();
    let size = new * bs;
    fs.image.copy(0, size.min(old * bs), file, sink)?;
    file.set_len(size)?;
    fs.update_resize_inode(file, &groups, old_n, new_n, reserved, gdt)?;
    let mut total = 0;
    let mut inodes = 0;
    for g in 0..new_n {
        sink.check_canceled()?;
        let start = fs.first + g * fs.bpg;
        let n = (new - start).min(fs.bpg);
        let prev = old.saturating_sub(start).min(fs.bpg);
        if prev == 0 {
            let mut gd = vec![0; fs.ds];
            let prefix = if fs.backup(g) { 1 + gdt + reserved } else { 0 };
            let allocated = prefix + 2 + itb;
            check(allocated <= n, "new group too small for metadata")?;
            for i in 0..3 {
                put_wide(&mut gd, 4 * i, 32 + 4 * i, start + prefix + i as u64);
            }
            let mut bb = vec![0xff; bs as usize];
            for i in allocated..n {
                mark(&mut bb, i, false);
            }
            let mut ib = vec![0xff; bs as usize];
            ib[..fs.ipg as usize / 8].fill(0);
            fs.save_bitmap(file, &mut gd, &bb, false)?;
            fs.save_bitmap(file, &mut gd, &ib, true)?;
            set_count(&mut gd, 12, 44, n - allocated)?;
            set_count(&mut gd, 14, 46, fs.ipg)?;
            if fs.info.feature_ro_compat & 0x410 != 0 {
                put16(&mut gd, 18, 4);
                set_count(&mut gd, 28, 50, fs.ipg)?;
            }
            groups.push(gd);
        } else if prev != n {
            let gd = &mut groups[g as usize];
            check(
                u16at(gd, 18) & 2 == 0,
                "uninitialized tail bitmap requires fsck",
            )?;
            let mut b = fs.block(wide(gd, 0, 32, is64))?;
            if fs.csum() {
                let sum = fs.bitmap_sum(&b, false);
                check(
                    u16at(gd, 24) == sum as u16 && (!is64 || u16at(gd, 56) == (sum >> 16) as u16),
                    "bad block bitmap checksum",
                )?;
            }
            let old_free = (0..prev).filter(|i| !used(&b, *i)).count() as u64;
            check(old_free == count(gd, 12, 44), "invalid bitmap free count")?;
            check(
                (n..prev).all(|i| !used(&b, i)),
                "shrink would discard allocated blocks",
            )?;
            for i in n.min(prev)..bs * 8 {
                mark(&mut b, i, i >= n);
            }
            set_count(gd, 12, 44, old_free + n - prev)?;
            fs.save_bitmap(file, gd, &b, false)?;
        }
        let gd = &mut groups[g as usize];
        let sum = fs.gd_sum(g, gd);
        put16(gd, 30, sum);
        total += count(gd, 12, 44);
        inodes += count(gd, 14, 46);
    }
    let mut sb = fs.sb.clone();
    put32(&mut sb, 0, (fs.ipg * new_n) as u32);
    put32(&mut sb, 16, inodes as u32);
    let r = wide(&sb, 8, 340, is64);
    check(r <= old, "invalid reserved blocks")?;
    for (lo, hi, n) in [
        (4, 336, new),
        (12, 344, total),
        (8, 340, (r as u128 * new as u128 / old as u128) as u64),
    ] {
        put32(&mut sb, lo, n as u32);
        if is64 {
            put32(&mut sb, hi, (n >> 32) as u32);
        }
    }
    if old_n != new_n {
        put32(&mut sb, 584, 0);
    }
    let mut table = groups.concat();
    table.resize((gdt * bs) as usize, 0);
    for g in 0..new_n {
        if !fs.backup(g) {
            continue;
        }
        sink.check_canceled()?;
        let start = (fs.first + g * fs.bpg) * bs;
        put16(&mut sb, 90, g.min(65535) as u16);
        if fs.csum() {
            let sum = !crc32c(&sb[..1020]);
            put32(&mut sb, 1020, sum);
        }
        write_at(file, if g == 0 { 1024 } else { start }, &sb)?;
        write_at(file, start + bs, &table)?;
    }
    file.set_permissions(fs.image.file.metadata()?.permissions())?;
    sink.check_canceled()?;
    drop(fs);
    commit(tmp, img_path)?;
    sink.progress(Some(100.0), "Resized EXT filesystem");
    Ok(size)
}
