use byteorder::{ByteOrder, LittleEndian as Le};
use ck_common::{CancelToken, CkResult, NoopSink};
use ck_fs::*;
use std::fs;

const BS: usize = 1024;
fn w(b: &mut [u8], p: usize, v: u16) {
    Le::write_u16(&mut b[p..], v)
}
fn d(b: &mut [u8], p: usize, v: u32) {
    Le::write_u32(&mut b[p..], v)
}
fn put(b: &mut [u8], p: usize, s: &[u8]) {
    b[p..p + s.len()].copy_from_slice(s)
}
fn inode(b: &mut [u8], id: usize, mode: u16, size: u32, ptr: u32) -> &mut [u8] {
    let pos = 5 * BS + 256 * (id - 1);
    let v = &mut b[pos..pos + 256];
    w(v, 0, mode);
    d(v, 4, size);
    w(v, 26, 1);
    d(v, 28, if ptr == 0 { 0 } else { 2 });
    d(v, 40, ptr);
    w(v, 128, 32);
    v
}
fn dir(b: &mut [u8], entries: &[(u32, u8, &str)]) {
    let mut p = 0;
    for (i, (id, t, name)) in entries.iter().enumerate() {
        let len = if i + 1 == entries.len() {
            BS - p
        } else {
            (8 + name.len()).next_multiple_of(4)
        };
        d(b, p, *id);
        w(b, p + 4, len as u16);
        b[p + 6] = name.len() as u8;
        b[p + 7] = *t;
        put(b, p + 8, name.as_bytes());
        p += len;
    }
}
fn fixture() -> Vec<u8> {
    let mut b = vec![0; 256 * BS];
    let sb = &mut b[BS..2 * BS];
    for (p, v) in [
        (0, 32),
        (4, 256),
        (12, 235),
        (16, 16),
        (20, 1),
        (32, 512),
        (36, 512),
        (40, 32),
        (76, 1),
        (84, 11),
        (92, 8),
        (96, 0x42),
    ] {
        d(sb, p, v);
    }
    w(sb, 56, 0xef53);
    w(sb, 58, 1);
    w(sb, 88, 256);
    put(sb, 120, b"system");
    put(sb, 136, b"/system");
    let gd = &mut b[2 * BS..];
    d(gd, 0, 3);
    d(gd, 4, 4);
    d(gd, 8, 5);
    w(gd, 12, 235);
    w(gd, 14, 16);
    w(gd, 16, 2);
    b[3 * BS..5 * BS].fill(255);
    for k in 20..255 {
        b[3 * BS + k / 8] &= !(1 << (k % 8));
    }
    b[4 * BS + 2..4 * BS + 4].fill(0);
    w(inode(&mut b, 2, 0x41ed, 1024, 13), 26, 3);
    w(inode(&mut b, 11, 0x41ed, 1024, 14), 26, 2);
    dir(
        &mut b[13 * BS..],
        &[
            (2, 2, "."),
            (2, 2, ".."),
            (11, 2, "bin"),
            (13, 7, "link"),
            (14, 7, "long"),
            (15, 1, "sparse"),
            (16, 1, "empty"),
        ],
    );
    dir(
        &mut b[14 * BS..],
        &[(11, 2, "."), (2, 2, ".."), (12, 1, "a.sh")],
    );
    let file = inode(&mut b, 12, 0x81ed, 5, 0);
    w(file, 2, 1000);
    w(file, 24, 2000);
    d(file, 28, 6);
    d(file, 32, 0x80000);
    w(file, 40, 0xf30a);
    w(file, 42, 1);
    w(file, 44, 4);
    w(file, 46, 1);
    d(file, 56, 20);
    d(file, 104, 17);
    d(file, 160, 0xea020000);
    let label = b"u:object_r:tool_exec:s0\0";
    file[164] = 7;
    file[165] = 6;
    w(file, 166, 68);
    d(file, 172, label.len() as u32);
    put(file, 180, b"selinux");
    put(file, 232, label);
    let tree = &mut b[20 * BS..];
    w(tree, 0, 0xf30a);
    w(tree, 2, 1);
    w(tree, 4, 84);
    w(tree, 16, 1);
    d(tree, 20, 15);
    put(&mut b, 15 * BS, b"hello");
    let ea = &mut b[17 * BS..];
    d(ea, 0, 0xea020000);
    d(ea, 4, 1);
    d(ea, 8, 1);
    ea[32] = 10;
    ea[33] = 6;
    w(ea, 34, 1004);
    d(ea, 40, 20);
    put(ea, 48, b"capability");
    d(ea, 1004, 0x02000001);
    d(ea, 1008, 0x1234);
    d(ea, 1016, 1);
    put(inode(&mut b, 13, 0xa1ff, 8, 0), 40, b"bin/a.sh");
    inode(&mut b, 14, 0xa1ff, 70, 16);
    b[16 * BS..16 * BS + 70].fill(b'a');
    let sparse = inode(&mut b, 15, 0x81a4, 12 * 1024 + 4, 0);
    d(sparse, 28, 4);
    d(sparse, 88, 18);
    d(&mut b, 18 * BS, 19);
    put(&mut b, 19 * BS, b"tail");
    inode(&mut b, 16, 0x81a4, 0, 0);
    b
}
#[test]
fn ext_tree_xattrs_links_and_resize() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let img = root.join("system.img");
    fs::write(&img, fixture())?;
    let info = inspect_ext4(&img)?;
    assert_eq!(info.volume_name, "system");
    assert_eq!(info.last_mounted, "/system");
    assert_eq!(info.block_size, 1024);
    let sink = NoopSink::new();
    let out = root.join("out");
    let stats = extract_ext4(&img, &out, root, "system", &sink)?;
    assert_eq!((stats.files, stats.dirs, stats.symlinks), (3, 2, 2));
    assert_eq!(fs::read(out.join("bin/a.sh"))?, b"hello");
    let sparse = fs::read(out.join("sparse"))?;
    assert!(sparse[..12 * BS].iter().all(|n| *n == 0));
    assert_eq!(&sparse[12 * BS..], b"tail");
    let cfg = fs::read_to_string(root.join("system_fs_config"))?;
    assert!(cfg.contains("system/bin/a.sh 1000 2000 0755 capabilities=0x100001234\n"));
    assert!(cfg.contains("system/link 0 0 0777 bin/a.sh\n"));
    assert!(cfg.contains(&format!("system/long 0 0 0777 {}\n", "a".repeat(70))));
    assert_eq!(
        fs::read_to_string(root.join("system_file_contexts"))?,
        "/system/bin/a\\.sh u:object_r:tool_exec:s0\n"
    );
    assert_eq!(fs::read_to_string(root.join("system_size.txt"))?, "262144");
    for (n, free) in [(300, 279), (700, 667), (220, 199)] {
        assert_eq!(resize_ext4(&img, n * 1024 + 1, &sink)?, n * 1024);
        let updated = inspect_ext4(&img)?;
        assert_eq!((updated.blocks_count, updated.free_blocks), (n, free));
        assert_eq!(fs::metadata(&img)?.len(), n * 1024);
    }
    extract_ext4(&img, &root.join("again"), root, "system", &sink)?;
    assert_eq!(fs::read(root.join("again/bin/a.sh"))?, b"hello");
    Ok(())
}

#[test]
fn sparse_super2_shrink_cannot_remove_backup_group() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let img = tmp.path().join("sparse.img");
    let sink = NoopSink::new();
    fs::write(&img, fixture())?;
    resize_ext4(&img, 700 * BS as u64, &sink)?;
    let mut original = fs::read(&img)?;
    d(&mut original, BS + 92, 8 | 0x0200);
    d(&mut original, BS + 588, 1);
    fs::write(&img, &original)?;
    assert!(matches!(
        resize_ext4(&img, 300 * BS as u64, &sink),
        Err(ck_common::CkError::Unsupported(msg)) if msg.contains("sparse_super2")
    ));
    assert_eq!(fs::read(&img)?, original);
    Ok(())
}

#[test]
fn reject_used_tail_cancel_and_corrupt_offsets() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let img = root.join("test.img");
    let original = fixture();
    fs::write(&img, &original)?;
    assert!(resize_ext4(&img, 20 * 1024, &NoopSink::new()).is_err());
    let token = CancelToken::new();
    token.cancel();
    assert!(resize_ext4(&img, 300 * 1024, &NoopSink::with_token(token)).is_err());
    assert_eq!(fs::read(&img)?, original);
    for (id, pos, value) in [
        (0, 2 * BS + 8, u32::MAX),
        (1, 20 * BS + 20, u32::MAX),
        (2, 13 * BS + 4, 0),
        (3, 5 * BS + 11 * 256 + 40, 0),
    ] {
        let mut b = original.clone();
        d(&mut b, pos, value);
        fs::write(&img, b)?;
        assert!(extract_ext4(
            &img,
            &root.join(format!("out{id}")),
            root,
            "system",
            &NoopSink::new()
        )
        .is_err());
    }
    fs::write(&img, &original[..original.len() - 1])?;
    assert!(inspect_ext4(&img).is_err());
    Ok(())
}
#[test]
fn reject_traversal_and_existing_destination() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let img = root.join("test.img");
    let mut b = fixture();
    put(&mut b, 14 * BS + 24 + 8, b"../x");
    fs::write(&img, b)?;
    let sink = NoopSink::new();
    assert!(extract_ext4(&img, &root.join("out"), root, "system", &sink).is_err());
    assert!(!root.join("out/x").exists());
    fs::write(&img, fixture())?;
    let out = root.join("other");
    fs::create_dir(&out)?;
    fs::write(out.join("empty"), b"keep")?;
    assert!(extract_ext4(&img, &out, root, "system", &sink).is_err());
    assert_eq!(fs::read(out.join("empty"))?, b"keep");
    Ok(())
}

#[test]
fn metadata_checksums_64_bit_descriptors_and_backups() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let img = root.join("metadata.img");
    let mut bytes = fixture();
    let sb = &mut bytes[BS..2 * BS];
    d(sb, 96, 0xc2);
    d(sb, 100, 0x401);
    w(sb, 254, 64);
    sb[104..120].fill(17);
    sb[373] = 1;
    let sum = !crc32c::crc32c(&sb[..1020]);
    d(sb, 1020, sum);
    let seed = crc32c::crc32c(&[17; 16]);
    let block_sum = !crc32c::crc32c_append(seed, &bytes[3 * BS..3 * BS + 64]);
    let inode_sum = !crc32c::crc32c_append(seed, &bytes[4 * BS..4 * BS + 4]);
    let gd = &mut bytes[2 * BS..2 * BS + 64];
    w(gd, 24, block_sum as u16);
    w(gd, 56, (block_sum >> 16) as u16);
    w(gd, 26, inode_sum as u16);
    w(gd, 58, (inode_sum >> 16) as u16);
    let sum = !crc32c::crc32c_append(crc32c::crc32c_append(seed, &[0; 4]), gd);
    w(gd, 30, sum as u16);
    fs::write(&img, bytes)?;
    let sink = NoopSink::new();
    resize_ext4(&img, 700 * 1024, &sink)?;
    let resized = fs::read(&img)?;
    for (group, addr) in [(0, BS), (1, 513 * BS)] {
        let sb = &resized[addr..addr + BS];
        assert_eq!(Le::read_u16(&sb[90..]), group);
        assert_eq!(Le::read_u32(&sb[1020..]), !crc32c::crc32c(&sb[..1020]));
        assert_eq!(
            &resized[addr + BS..addr + BS + 128],
            &resized[2 * BS..2 * BS + 128]
        );
    }
    resize_ext4(&img, 300 * 1024, &sink)?;
    let mut damaged = fs::read(&img)?;
    damaged[3 * BS] ^= 1;
    fs::write(&img, &damaged)?;
    assert!(resize_ext4(&img, 310 * 1024, &sink).is_err());
    assert_eq!(fs::read(&img)?, damaged);
    Ok(())
}
