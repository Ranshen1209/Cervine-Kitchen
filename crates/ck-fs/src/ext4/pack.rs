//! Journal-free EXT4 with initialized bitmaps, sparse backups and GDT_CSUM.
//! Allocate in increasing physical order so unused tail groups can be removed.
use super::resize::{group_crc, sparse_backup, write_at};
use super::*;
use crate::fs_patch::{
    scan, security_attrs, validate_component, Hardlinks, PackConfig, SecurityAttr, Source,
};
use ck_common::FsConfigEntry;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
};

const BS: u64 = 4096;
const BITS: u64 = BS * 8;
const INODE: u64 = 256;
const EA_MAGIC: u32 = 0xea020000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Ext4PackOptions {
    pub volume_name: Option<String>,
    pub mount_point: String,
    pub block_size: u32,
    pub size_bytes: Option<u64>,
    pub timestamp: Option<u64>,
    pub uuid: Option<[u8; 16]>,
}
impl Default for Ext4PackOptions {
    fn default() -> Self {
        Self {
            volume_name: None,
            mount_point: String::new(),
            block_size: BS as u32,
            size_bytes: None,
            timestamp: None,
            uuid: None,
        }
    }
}

enum Content {
    Directory(Vec<u8>),
    Link(String),
    File(PathBuf),
}
struct Node {
    ino: u32,
    rule: FsConfigEntry,
    kind: u16,
    links: u32,
    attrs: Vec<SecurityAttr>,
    size: u64,
    content: Content,
}

// The last dirent spans the unused part of its block.
fn dirent(dir: &mut Vec<u8>, last: &mut usize, name: &str, ino: u32, kind: u16) -> CkResult<()> {
    let len = (8 + name.len()).next_multiple_of(4);
    let mut pos = *last;
    if !dir.is_empty() {
        let old = (8 + dir[pos + 6] as usize).next_multiple_of(4);
        if pos + old + len <= dir.len() {
            put16(dir, pos + 4, old as u16);
            pos += old;
        } else {
            pos = dir.len();
        }
    }
    if pos == dir.len() {
        check(pos < 64 * 1024 * 1024, "EXT4 directory exceeds 64 MiB")?;
        dir.resize(pos + BS as usize, 0);
    }
    *last = pos;
    let rec = &mut dir[pos..];
    put32(rec, 0, ino);
    let remaining = rec.len() as u16;
    put16(rec, 4, remaining);
    rec[6] = name.len() as u8;
    rec[7] = match kind {
        DIR => 2,
        LINK => 7,
        _ => 1,
    };
    rec[8..8 + name.len()].copy_from_slice(name.as_bytes());
    Ok(())
}

fn collect(
    src: &Path,
    part: &str,
    config: &PackConfig,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<Node>> {
    let mut sources = scan(src, part, || sink.check_canceled())?;
    let lost = format!("{part}/lost+found");
    let lf = if let Some(i) = sources.iter().position(|s| s.key == lost) {
        check(sources[i].dir, "lost+found must be a directory")?;
        sources.remove(i)
    } else {
        Source {
            key: lost,
            path: src.join("lost+found"),
            dir: true,
            link: None,
        }
    };
    sources.insert(1, lf);
    check(
        sources.len() <= u32::MAX as usize - 10,
        "too many EXT4 inodes",
    )?;
    let mut nodes: Vec<Node> = Vec::with_capacity(sources.len());
    let mut dirs = HashMap::<String, (usize, usize)>::new();
    let mut hardlinks = Hardlinks::default();
    for s in sources {
        sink.check_canceled()?;
        let i = hardlinks.index(&s, nodes.len())?;
        let ino = if i == 0 { 2 } else { i as u32 + 10 };
        let kind = s.kind();
        let parent = if let Some((key, name)) = s.key.rsplit_once('/') {
            let (idx, last) = dirs
                .get_mut(key)
                .ok_or_else(|| invalid("missing EXT4 parent"))?;
            let p = &mut nodes[*idx];
            let Content::Directory(dir) = &mut p.content else {
                return Err(invalid("bad EXT4 parent"));
            };
            dirent(dir, last, name, ino, kind)?;
            p.size = dir.len() as u64;
            p.links += u32::from(kind == DIR);
            p.ino
        } else {
            2
        };
        if i < nodes.len() {
            check(nodes[i].links < 65000, "too many EXT4 hardlinks")?;
            nodes[i].links += 1;
            continue;
        }
        let (mut rule, label) = config.rule(&s, i == 0);
        if i == 1 && !config.has_rule(&s.key) {
            rule.mode = 0o700;
        }
        let (content, size) = if s.dir {
            let mut dir = Vec::new();
            let mut last = 0;
            dirent(&mut dir, &mut last, ".", ino, DIR)?;
            dirent(&mut dir, &mut last, "..", parent, DIR)?;
            dirs.insert(s.key, (i, last));
            (Content::Directory(dir), BS)
        } else if let Some(target) = s.link {
            check(
                !target.is_empty()
                    && target.len() < BS as usize
                    && !target.contains(['\0', '\r', '\n']),
                "bad EXT4 link",
            )?;
            let size = target.len() as u64;
            (Content::Link(target), size)
        } else {
            let size = s.path.metadata()?.len();
            check(size.div_ceil(BS) <= u32::MAX as u64, "oversized EXT4 file")?;
            (Content::File(s.path), size)
        };
        let attrs = security_attrs(&rule, label)?;
        nodes.push(Node {
            ino,
            rule,
            kind,
            links: if s.dir { 2 } else { 1 },
            attrs,
            size,
            content,
        });
    }
    Ok(nodes)
}

fn ea_bytes(attrs: &[SecurityAttr]) -> usize {
    attrs
        .iter()
        .map(|(name, value)| {
            (16 + name.len()).next_multiple_of(4) + value.len().next_multiple_of(4)
        })
        .sum::<usize>()
        + 4
}

// In-inode value offsets start just past the EA magic. External offsets
// include the whole header and their entries carry the Linux name/value hash.
fn xattrs(b: &mut [u8], attrs: &[SecurityAttr], external: bool) -> CkResult<()> {
    let mut pos = if external { 32 } else { 0 };
    check(
        pos + ea_bytes(attrs) <= b.len(),
        "EXT4 attributes too large",
    )?;
    if external {
        put32(b, 0, EA_MAGIC);
        put32(b, 4, 1);
        put32(b, 8, 1);
    }
    let mut end = b.len();
    // For security.* the shorter "selinux" sorts before "capability".
    for (name, value) in attrs.iter().rev() {
        end -= value.len().next_multiple_of(4);
        b[pos] = name.len() as u8;
        b[pos + 1] = 6;
        put16(b, pos + 2, end as u16);
        put32(b, pos + 8, value.len() as u32);
        b[pos + 16..pos + 16 + name.len()].copy_from_slice(name);
        b[end..end + value.len()].copy_from_slice(value);
        if external {
            let mut hash = name.iter().fold(0u32, |h, &v| h.rotate_left(5) ^ v as u32);
            for word in b[end..end + value.len().next_multiple_of(4)].chunks_exact(4) {
                hash = hash.rotate_left(16) ^ u32at(word, 0);
            }
            put32(b, pos + 12, hash);
        }
        pos += (16 + name.len()).next_multiple_of(4);
    }
    Ok(())
}

struct Group {
    start: u64,
    bitmap: u64,
    next: u64,
    end: u64,
    dirs: u16,
}
struct Layout {
    blocks: u64,
    bpg: u64,
    ipg: u64,
    groups: Vec<Group>,
    current: usize,
}
impl Layout {
    fn new(nodes: &[Node], size: Option<u64>) -> CkResult<Self> {
        let inodes = nodes.len() as u64 + 9;
        let mut data = 0;
        for n in nodes {
            if n.kind != LINK || n.size >= 60 {
                data = add(data, n.size.div_ceil(BS))?;
            }
            data = add(data, u64::from(ea_bytes(&n.attrs) > 120))?;
        }
        let blocks = if let Some(size) = size {
            check(size % BS == 0, "EXT4 size must be block aligned")?;
            size / BS
        } else {
            // Leave room for tables, extent nodes and future changes.
            (data + inodes.div_ceil(16) + data / 32 + 256).max(1024)
        };
        check(
            (8..=u32::MAX as u64).contains(&blocks) && data < blocks,
            "invalid EXT4 image size",
        )?;
        let min_groups = blocks.div_ceil(BITS).max(inodes.div_ceil(BITS));
        // Balance short last groups so that even a tiny tail fits its tables.
        let bpg = if min_groups == 1 {
            BITS
        } else {
            blocks.div_ceil(min_groups).next_multiple_of(8)
        };
        let count = blocks.div_ceil(bpg);
        let ipg = inodes.div_ceil(count).max(16).next_multiple_of(16);
        check(
            ipg <= BITS && ipg * count <= u32::MAX as u64 && bpg >= 256,
            "bad EXT4 inode density",
        )?;
        let gdt = (count * 32).div_ceil(BS);
        let mut groups = Vec::new();
        for g in 0..count {
            let start = g * bpg;
            let end = blocks.min(start + bpg);
            let bitmap = start + if sparse_backup(g) { 1 + gdt } else { 0 };
            let next = bitmap + 2 + ipg / 16;
            check(next <= end, "EXT4 group too small for metadata")?;
            groups.push(Group {
                start,
                bitmap,
                next,
                end,
                dirs: 0,
            });
        }
        Ok(Self {
            blocks,
            bpg,
            ipg,
            groups,
            current: 0,
        })
    }
    fn allocate(&mut self, want: u64) -> CkResult<(u64, u64)> {
        while let Some(g) = self.groups.get_mut(self.current) {
            if g.next < g.end {
                let start = g.next;
                let n = want.min(g.end - start);
                g.next += n;
                return Ok((start, n));
            }
            self.current += 1;
        }
        Err(invalid("EXT4 image too small for data"))
    }
}

fn extent_header(b: &mut [u8], count: usize, depth: u16) {
    put16(b, 0, 0xf30a);
    put16(b, 2, count as u16);
    put16(b, 4, (b.len() / 12 - 1) as u16);
    put16(b, 6, depth);
}
fn extent_tree(
    file: &mut File,
    layout: &mut Layout,
    root: &mut [u8],
    mut records: Vec<[u8; 12]>,
) -> CkResult<u64> {
    let mut extra = 0;
    let mut depth = 0;
    while records.len() > 4 {
        let mut parents = Vec::new();
        for chunk in records.chunks(BS as usize / 12 - 1) {
            let mut block = [0; BS as usize];
            extent_header(&mut block, chunk.len(), depth);
            block[12..12 + chunk.len() * 12].copy_from_slice(chunk.as_flattened());
            let (addr, _) = layout.allocate(1)?;
            write_at(file, addr * BS, &block)?;
            let mut index = [0; 12];
            put32(&mut index, 0, u32at(&chunk[0], 0));
            put32(&mut index, 4, addr as u32);
            parents.push(index);
            extra += 1;
        }
        depth += 1;
        records = parents;
    }
    extent_header(root, records.len(), depth);
    root[12..12 + records.len() * 12].copy_from_slice(records.as_flattened());
    Ok(extra)
}

fn write_node(
    file: &mut File,
    layout: &mut Layout,
    n: &Node,
    time: u32,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let mut b = [0; INODE as usize];
    put16(&mut b, 0, n.kind | (n.rule.mode as u16 & 0xfff));
    put16(&mut b, 2, n.rule.uid as u16);
    put16(&mut b, 24, n.rule.gid as u16);
    put16(&mut b, 120, (n.rule.uid >> 16) as u16);
    put16(&mut b, 122, (n.rule.gid >> 16) as u16);
    put32(&mut b, 4, n.size as u32);
    put32(&mut b, 108, (n.size >> 32) as u32);
    for off in [8, 12, 16] {
        put32(&mut b, off, time);
    }
    put16(&mut b, 26, if n.links > 65000 { 1 } else { n.links as u16 });
    let mut allocated = 0;
    // 256 - 128 legacy bytes - 4-byte EA magic leaves 124 bytes.
    // Use a smaller extra_isize when both Android security attributes fit.
    let extra = if (93..=120).contains(&ea_bytes(&n.attrs)) {
        4
    } else {
        32
    };
    put16(&mut b, 128, extra);
    if extra >= 24 {
        put32(&mut b, 144, time);
    }
    if !n.attrs.is_empty() {
        let start = 128 + extra as usize;
        if ea_bytes(&n.attrs) <= 120 {
            put32(&mut b, start, EA_MAGIC);
            xattrs(&mut b[start + 4..], &n.attrs, false)?;
        } else {
            let mut block = [0; BS as usize];
            xattrs(&mut block, &n.attrs, true)?;
            let (addr, _) = layout.allocate(1)?;
            write_at(file, addr * BS, &block)?;
            put32(&mut b, 104, addr as u32);
            allocated += 1;
        }
    }
    if n.kind == LINK && n.size < 60 {
        if let Content::Link(target) = &n.content {
            b[40..40 + target.len()].copy_from_slice(target.as_bytes());
        }
    } else {
        put32(&mut b, 32, 0x80000);
        let mut input: Box<dyn Read + '_> = match &n.content {
            Content::Directory(data) => Box::new(&data[..]),
            Content::Link(target) => Box::new(target.as_bytes()),
            Content::File(path) => Box::new(File::open(path)?),
        };
        let mut records = Vec::new();
        let mut remaining = n.size;
        while remaining > 0 {
            let (addr, count) = layout.allocate(remaining.div_ceil(BS))?;
            let mut record = [0; 12];
            put32(&mut record, 0, ((n.size - remaining) / BS) as u32);
            put16(&mut record, 4, count as u16);
            put32(&mut record, 8, addr as u32);
            records.push(record);
            file.seek(SeekFrom::Start(addr * BS))?;
            let mut len = remaining.min(count * BS);
            remaining -= len;
            allocated += count;
            while len != 0 {
                sink.check_canceled()?;
                let chunk = len.min(1024 * 1024);
                check(
                    io::copy(&mut input.by_ref().take(chunk), file)? == chunk,
                    "short EXT4 source",
                )?;
                len -= chunk;
            }
        }
        allocated += extent_tree(file, layout, &mut b[40..100], records)?;
    }
    let sectors = allocated * 8;
    put32(&mut b, 28, sectors as u32);
    put16(&mut b, 116, (sectors >> 32) as u16);
    let idx = n.ino as u64 - 1;
    let group = &mut layout.groups[(idx / layout.ipg) as usize];
    group.dirs += u16::from(n.kind == DIR);
    write_at(file, (group.bitmap + 2) * BS + idx % layout.ipg * INODE, &b)
}

fn bitmap(used: u64, valid: u64) -> [u8; BS as usize] {
    let mut bytes = [0xff; BS as usize];
    for i in used..valid {
        bytes[i as usize / 8] &= !(1 << (i % 8));
    }
    bytes
}
fn finish(
    file: &mut File,
    layout: &Layout,
    opts: &Ext4PackOptions,
    label: &str,
    used: u64,
    time: u32,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let uuid = opts.uuid.unwrap_or([0; 16]);
    let mut table = vec![0; layout.groups.len() * 32];
    let mut free = 0;
    for (i, g) in layout.groups.iter().enumerate() {
        sink.check_canceled()?;
        let used_inodes = used.saturating_sub(i as u64 * layout.ipg).min(layout.ipg);
        let available = layout.ipg - used_inodes;
        write_at(
            file,
            g.bitmap * BS,
            &bitmap(g.next - g.start, g.end - g.start),
        )?;
        write_at(file, (g.bitmap + 1) * BS, &bitmap(used_inodes, layout.ipg))?;
        let gd = &mut table[i * 32..i * 32 + 32];
        for j in 0..3 {
            put32(gd, j * 4, g.bitmap as u32 + j as u32);
        }
        put16(gd, 12, (g.end - g.next) as u16);
        put16(gd, 14, available as u16);
        put16(gd, 16, g.dirs);
        put16(gd, 18, 4); // INODE_ZEROED
        put16(gd, 28, available as u16);
        let sum = group_crc(&uuid, i as u32, gd);
        put16(gd, 30, sum);
        free += g.end - g.next;
    }
    let mut sb = [0; 1024];
    let total = layout.ipg * layout.groups.len() as u64;
    put32(&mut sb, 0, total as u32);
    put32(&mut sb, 4, layout.blocks as u32);
    put32(&mut sb, 12, free as u32);
    put32(&mut sb, 16, (total - used) as u32);
    for off in [24, 28] {
        put32(&mut sb, off, 2);
    }
    for off in [32, 36] {
        put32(&mut sb, off, layout.bpg as u32);
    }
    put32(&mut sb, 40, layout.ipg as u32);
    for off in [48, 64, 264] {
        put32(&mut sb, off, time);
    }
    put16(&mut sb, 54, 0xffff);
    put16(&mut sb, 56, 0xef53);
    put16(&mut sb, 58, 1);
    put16(&mut sb, 60, 1);
    put32(&mut sb, 76, 1);
    put32(&mut sb, 84, 11);
    put16(&mut sb, 88, INODE as u16);
    put32(&mut sb, 92, 8); // EXT_ATTR
    put32(&mut sb, 96, 0x42); // FILETYPE | EXTENTS

    // SPARSE_SUPER, LARGE_FILE, HUGE_FILE, GDT_CSUM, DIR_NLINK, EXTRA_ISIZE
    put32(&mut sb, 100, 0x7b);
    sb[104..120].copy_from_slice(&uuid);
    sb[120..120 + label.len()].copy_from_slice(label.as_bytes());
    sb[136..136 + opts.mount_point.len()].copy_from_slice(opts.mount_point.as_bytes());
    put16(&mut sb, 348, 4);
    put16(&mut sb, 350, 32);
    for (i, g) in layout.groups.iter().enumerate() {
        if sparse_backup(i as u64) {
            sink.check_canceled()?;
            put16(&mut sb, 90, i.min(65535) as u16);
            write_at(file, if i == 0 { 1024 } else { g.start * BS }, &sb)?;
            write_at(file, (g.start + 1) * BS, &table)?;
        }
    }
    Ok(())
}

/// Build a raw 4 KiB EXT4 image. A requested size is exact and block aligned.
pub fn pack_ext4_builtin(
    src_dir: &Path,
    out_img: &Path,
    config_dir: &Path,
    partition_name: &str,
    opts: &Ext4PackOptions,
    sink: &dyn ProgressSink,
) -> CkResult<Ext4SuperblockInfo> {
    sink.check_canceled()?;
    validate_component(partition_name)?;
    check(
        opts.block_size as u64 == BS,
        "only 4096-byte EXT4 blocks are supported",
    )?;
    let mut default_label = partition_name;
    while default_label.len() > 16 {
        default_label = &default_label[..default_label
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)];
    }
    let label = opts.volume_name.as_deref().unwrap_or(default_label);
    check(
        label.len() <= 16
            && !label.contains('\0')
            && opts.mount_point.len() <= 64
            && !opts.mount_point.contains('\0'),
        "invalid EXT4 label or mount point",
    )?;
    let time = u32::try_from(opts.timestamp.unwrap_or(0))
        .map_err(|_| invalid("EXT4 timestamp exceeds 32 bits"))?;
    let config = PackConfig::load(config_dir, partition_name)?;
    let nodes = collect(src_dir, partition_name, &config, sink)?;
    let mut layout = Layout::new(&nodes, opts.size_bytes)?;
    let out_img = ck_common::to_long_path(out_img);
    let mut tmp = atomic_file(&out_img)?;
    let file = tmp.as_file_mut();
    file.set_len(layout.blocks * BS)?;
    for (i, node) in nodes.iter().enumerate() {
        sink.check_canceled()?;
        write_node(file, &mut layout, node, time, sink)?;
        if i % 128 == 0 {
            sink.progress(
                Some(i as f32 * 95.0 / nodes.len() as f32),
                "Packing EXT4 files",
            );
        }
    }
    finish(
        file,
        &layout,
        opts,
        label,
        nodes.len() as u64 + 9,
        time,
        sink,
    )?;
    let info = inspect_ext4(tmp.path())?;
    sink.check_canceled()?;
    commit(tmp, &out_img)?;
    sink.progress(Some(100.0), "Packed EXT4");
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn multi_level_extent_indexes() -> CkResult<()> {
        // 1361 runs need five leaves, so even the indexes must spill out
        // of the four-entry inode root.
        let mut layout = Layout::new(&[], Some(4096 * BS))?;
        let mut file = tempfile::tempfile()?;
        let mut root = [0; 60];
        let mut runs = Vec::new();
        for logical in 0..1361 {
            let (addr, _) = layout.allocate(2)?;
            let mut run = [0; 12];
            put32(&mut run, 0, logical);
            put16(&mut run, 4, 1);
            put32(&mut run, 8, addr as u32);
            runs.push(run);
        }
        assert_eq!(
            extent_tree(&mut file, &mut layout, &mut root, runs.clone())?,
            6
        );
        assert_eq!(u16at(&root, 6), 2);
        let mut index = [0; 4096];
        file.seek(SeekFrom::Start(u32at(&root, 16) as u64 * BS))?;
        file.read_exact(&mut index)?;
        assert_eq!(u16at(&index, 2), 5);
        assert_eq!(u16at(&index, 6), 1);
        for (j, chunk) in runs.chunks(340).enumerate() {
            let off = 12 * (j + 1);
            assert_eq!(u32at(&index, off), u32at(&chunk[0], 0));
            let mut leaf = [0; 4096];
            file.seek(SeekFrom::Start(u32at(&index, off + 4) as u64 * BS))?;
            file.read_exact(&mut leaf)?;
            assert_eq!(u16at(&leaf, 2) as usize, chunk.len());
            assert_eq!(u16at(&leaf, 6), 0);
            assert_eq!(&leaf[12..12 + chunk.len() * 12], chunk.as_flattened());
        }
        Ok(())
    }
}
