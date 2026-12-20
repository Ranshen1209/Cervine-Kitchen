use super::*;
use ck_common::NoopSink;
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
};

fn write_block(f: &mut fs::File, n: u64, b: &[u8]) -> CkResult<()> {
    f.seek(SeekFrom::Start(n * 4096))?;
    f.write_all(b)?;
    Ok(())
}

fn checkpoint(version: u64, alternate: bool) -> [u8; 4096] {
    let mut b = [0; 4096];
    put64(&mut b, 0, version);
    put32(&mut b, 132, 5);
    put32(&mut b, 136, 6);
    put32(&mut b, 140, 1);
    put32(&mut b, 144, 8);
    put32(&mut b, 148, 5);
    put32(&mut b, 152, 11);
    put32(&mut b, 156, 64);
    put32(&mut b, 160, 64);
    put32(&mut b, 164, 4092);
    if alternate {
        b[256] = 0x80;
    }
    let crc = checksum(MAGIC, &b[..4092]);
    put32(&mut b, 4092, crc);
    b
}
fn node(nid: u32, ino: u32, mode: u16, flags: u8, size: u64) -> [u8; 4096] {
    let mut b = [0; 4096];
    put16(&mut b, 0, mode);
    b[3] = flags;
    put32(&mut b, 4, 100123);
    put32(&mut b, 8, 2000);
    put32(&mut b, 12, 1);
    put64(&mut b, 16, size);
    put64(&mut b, 24, 1);
    put32(&mut b, 4072, nid);
    put32(&mut b, 4076, ino);
    b
}
fn dentries(buf: &mut [u8], entries: &[(u32, &str, u8)]) {
    let n = if buf.len() == 4096 { 214 } else { 182 };
    let mut slot = 0;
    for &(id, name, kind) in entries {
        let start = buf.len() - 19 * n + 11 * slot;
        let pos = buf.len() - 8 * n + 8 * slot;
        put32(buf, start + 4, id);
        put16(buf, start + 8, name.len() as u16);
        buf[start + 10] = kind;
        buf[pos..pos + name.len()].copy_from_slice(name.as_bytes());
        for _ in 0..name.len().div_ceil(8) {
            buf[slot / 8] |= 1 << (slot % 8);
            slot += 1;
        }
    }
}
fn ea(b: &mut [u8], name: &[u8], value: &[u8]) {
    put32(b, 0, 0xf2f52011);
    put32(b, 4, 1);
    b[24] = 6;
    b[25] = name.len() as u8;
    put16(b, 26, value.len() as u16);
    b[28..28 + name.len()].copy_from_slice(name);
    b[28 + name.len()..28 + name.len() + value.len()].copy_from_slice(value);
}

fn fixture(path: &Path) -> CkResult<()> {
    let mut f = fs::File::create(path)?;
    f.set_len(5120 * 4096)?;
    let mut b = [0; 4096];
    let sb = &mut b[1024..];
    put32(sb, 0, MAGIC);
    put16(sb, 4, 1);
    put16(sb, 6, 15);
    for (p, v) in [
        (8, 9),
        (12, 3),
        (16, 12),
        (20, 9),
        (24, 1),
        (28, 1),
        (44, 2),
        (48, 9),
        (52, 2),
        (56, 2),
        (60, 2),
        (64, 1),
        (68, 2),
        (72, 512),
        (76, 512),
        (80, 1536),
        (84, 2560),
        (88, 3584),
        (92, 4096),
        (96, 3),
        (100, 1),
        (104, 2),
        (2180, 0x4000),
    ] {
        put32(sb, p, v);
    }
    put64(sb, 36, 5120);
    sb[108..124].fill(17);
    for (i, c) in "测试".encode_utf16().enumerate() {
        put16(sb, 124 + i * 2, c);
    }
    write_block(&mut f, 0, &b)?;
    write_block(&mut f, 1, &b)?;
    for (start, version) in [(512, 10), (1024, 11)] {
        let cp = checkpoint(version, version == 11);
        write_block(&mut f, start, &cp)?;
        write_block(&mut f, start + 5, &cp)?;
    }
    // Root exists only in the newer compact NAT journal. Other nodes
    // exist only in copy 1 of the first paired NAT segment.
    let mut journal = [0; 4096];
    put16(&mut journal, 0, 1);
    put32(&mut journal, 2, 3);
    put32(&mut journal, 7, 3);
    put32(&mut journal, 11, 4096);
    write_block(&mut f, 1025, &journal)?;
    let mut nat = [0; 4096];
    for (id, owner) in [
        (4, 4),
        (5, 5),
        (6, 6),
        (7, 7),
        (8, 7),
        (9, 7),
        (10, 7),
        (11, 7),
    ] {
        put32(&mut nat, id * 9 + 1, owner);
        put32(&mut nat, id * 9 + 5, 4093 + id as u32);
    }
    write_block(&mut f, 3072, &nat)?;
    let mut root = node(3, 3, 0x41ed, 5, 3488);
    dentries(
        &mut root[364..3852],
        &[
            (3, ".", 2),
            (3, "..", 2),
            (4, "dir", 2),
            (5, "inline.txt", 1),
        ],
    );
    ea(
        &mut root[3852..4052],
        b"selinux",
        b"u:object_r:system_file:s0\0",
    );
    write_block(&mut f, 4096, &root)?;
    let mut dir = node(4, 4, 0x41e8, 0, 8192);
    put32(&mut dir, 360, 4200);
    put32(&mut dir, 364, 4201);
    write_block(&mut f, 4097, &dir)?;
    let mut first = [0; 4096];
    dentries(&mut first, &[(4, ".", 2), (3, "..", 2), (6, "link", 7)]);
    write_block(&mut f, 4200, &first)?;
    let mut second = [0; 4096];
    dentries(&mut second, &[(7, "block", 1)]);
    write_block(&mut f, 4201, &second)?;
    let mut small = node(5, 5, 0x81a4, 0x2a, 5);
    put16(&mut small, 360, 12);
    small[376..381].copy_from_slice(b"hello");
    write_block(&mut f, 4098, &small)?;
    let mut link = node(6, 6, 0xa1ff, 0x0a, 5);
    link[364..369].copy_from_slice(b"block");
    write_block(&mut f, 4099, &link)?;
    // Sparse file with data at the inode, direct and first indirect levels.
    let mut file = node(7, 7, 0x89ed, 0, (923 + 2 * 1018) * 4096 + 3);
    put32(&mut file, 76, 8);
    put32(&mut file, 360, 4202);
    put32(&mut file, 4052, 9);
    put32(&mut file, 4060, 10);
    write_block(&mut f, 4100, &file)?;
    let mut attr = node(8, 7, 0, 0, 0);
    attr[..4072].fill(0);
    let mut caps = [0; 20];
    put32(&mut caps, 0, 0x02000001);
    put32(&mut caps, 4, 3);
    put32(&mut caps, 12, 1);
    ea(&mut attr, b"capability", &caps);
    write_block(&mut f, 4101, &attr)?;
    for (id, addr) in [(9, 4203), (10, 11), (11, 4204)] {
        let mut ptr = node(id, 7, 0, 0, 0);
        ptr[..4072].fill(0);
        put32(&mut ptr, 0, addr);
        write_block(&mut f, 4093 + id as u64, &ptr)?;
    }
    write_block(&mut f, 4202, b"first")?;
    write_block(&mut f, 4203, b"direct")?;
    write_block(&mut f, 4204, b"end")?;
    Ok(())
}

#[test]
fn compressed_file_without_cluster_marker_is_rejected() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let img = tmp.path().join("compressed.img");
    fixture(&img)?;
    for flagged in [true, false] {
        let out = tmp.path().join(flagged.to_string());
        let mut file = node(7, 7, 0x81a4, EXTRA_ATTR, 924 * 4096);
        put16(&mut file, ADDRS, 36);
        if flagged {
            put32(&mut file, 80, F2FS_COMPR_FL);
        } else {
            put64(&mut file, ADDRS + 24, 1);
        }
        file[ADDRS + 33] = 2;
        put32(&mut file, NIDS, 9);
        write_block(
            &mut fs::OpenOptions::new().write(true).open(&img)?,
            4100,
            &file,
        )?;
        assert!(matches!(
            extract_f2fs(&img, &out, tmp.path(), "p", &NoopSink::new()),
            Err(ck_common::CkError::Unsupported(msg)) if msg.contains("compressed F2FS")
        ));
        assert!(!out.join("dir/block").exists());
    }
    Ok(())
}

#[test]
fn snapshot_roundtrip() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let path = base.join("test.img");
    fixture(&path)?;
    let info = inspect_f2fs(&path)?;
    assert_eq!((info.major_version, info.minor_version), (1, 15));
    assert_eq!(info.volume_name, "测试");
    assert_eq!(info.uuid, [17; 16]);
    assert!(info.readonly);
    let sink = NoopSink::new();
    let out = base.join("out");
    let result = extract_f2fs(&path, &out, base, "p", &sink)?;
    assert_eq!((result.files, result.dirs, result.symlinks), (2, 2, 1));
    assert_eq!(fs::read(out.join("inline.txt"))?, b"hello");
    let mut data = vec![0; (923 + 2 * 1018) * 4096 + 3];
    data[..5].copy_from_slice(b"first");
    data[923 * 4096..923 * 4096 + 6].copy_from_slice(b"direct");
    data[(923 + 2 * 1018) * 4096..].copy_from_slice(b"end");
    assert_eq!(fs::read(out.join("dir/block"))?, data);
    #[cfg(unix)]
    assert_eq!(fs::read_link(out.join("dir/link"))?, Path::new("block"));
    #[cfg(windows)]
    assert_eq!(
        fs::read(out.join("dir/link"))?,
        b"!<symlink>\xff\xfeb\0l\0o\0c\0k\0\0\0"
    );
    assert_eq!(
        fs::read_to_string(base.join("p_file_contexts"))?,
        "/p u:object_r:system_file:s0\n"
    );
    assert_eq!(fs::read_to_string(base.join("p_size.txt"))?, "20971520");
    assert_eq!(fs::read_to_string(base.join("p_fs_config"))?,"p 100123 2000 0755\np/dir 100123 2000 0750\np/dir/block 100123 2000 4755 capabilities=0x100000003\np/dir/link 100123 2000 0777 block\np/inline.txt 100123 2000 0644\n");
    Ok(())
}

#[test]
fn backup_and_torn_checkpoint() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("test.img");
    fixture(&path)?;
    let mut f = fs::OpenOptions::new().write(true).open(&path)?;
    write_block(&mut f, 0, &[0; 4096])?;
    write_block(&mut f, 1029, &[0; 4096])?;
    let mut image = Image::open(&path)?;
    let sb = Super::open(&mut image)?;
    assert_eq!(Checkpoint::active(&mut image, &sb)?.version, 10);
    write_block(&mut f, 512, &[0; 4096])?;
    assert!(Checkpoint::active(&mut image, &sb).is_err());
    write_block(&mut f, 1, &[0; 4096])?;
    assert!(inspect_f2fs(&path).is_err());
    Ok(())
}

#[test]
fn normal_summary_and_invalid_node_footer() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("normal.img");
    fixture(&path)?;
    let mut f = fs::OpenOptions::new().write(true).open(&path)?;
    let mut cp = checkpoint(12, true);
    put32(&mut cp, 132, 1);
    put32(&mut cp, 136, 8);
    let crc = checksum(MAGIC, &cp[..4092]);
    put32(&mut cp, 4092, crc);
    write_block(&mut f, 512, &cp)?;
    write_block(&mut f, 519, &cp)?;
    let mut bytes = [0; 4096];
    put16(&mut bytes, 3584, 1);
    put32(&mut bytes, 3586, 3);
    put32(&mut bytes, 3591, 3);
    put32(&mut bytes, 3595, 4096);
    write_block(&mut f, 513, &bytes)?;
    let mut image = Image::open(&path)?;
    let sb = Super::open(&mut image)?;
    let active = Checkpoint::active(&mut image, &sb)?;
    assert_eq!(active.version, 12);
    assert_eq!(active.journal.get(&3), Some(&(3, 4096)));
    write_block(&mut f, 4096, &[0; 4096])?;
    assert!(extract_f2fs(
        &path,
        &tmp.path().join("out"),
        tmp.path(),
        "p",
        &NoopSink::new()
    )
    .is_err());
    assert!(!tmp.path().join("p_fs_config").exists());
    Ok(())
}
