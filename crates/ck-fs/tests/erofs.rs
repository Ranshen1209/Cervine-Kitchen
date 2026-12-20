use byteorder::{ByteOrder, LittleEndian as Le};
use ck_common::{CancelToken, CkResult, NoopSink};
use ck_fs::*;
use std::{collections::HashMap, fs, path::Path};

fn marker(p: &Path, s: &str) -> CkResult<()> {
    let mut bytes = b"!<symlink>\xff\xfe".to_vec();
    bytes.extend(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    fs::write(p, bytes)?;
    Ok(())
}
#[test]
fn erofs_all_codecs_roundtrip() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let src = base.join("source");
    fs::create_dir_all(src.join("bin/sub"))?;
    let data = b"compressible payload\n".repeat(7500);
    fs::write(src.join("bin/sub/app"), &data)?;
    fs::write(src.join("zero"), [])?;
    fs::write(src.join("a+b.txt"), b"inline me")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("bin/sub/app", src.join("link"))?;
    #[cfg(windows)]
    marker(&src.join("link"), "bin/sub/app")?;
    let cfg = base.join("config");
    fs::create_dir(&cfg)?;
    fs::write(cfg.join("vendor_fs_config"),"vendor/bin/sub/app 100123 2000 4755 capabilities=0x100001234\nvendor/link 0 0 0777 bin/sub/app\n")?;
    fs::write(
        cfg.join("vendor_file_contexts"),
        "/vendor(/.*)? u:object_r:vendor_file:s0\n/vendor/bin/sub/app u:object_r:app_exec:s0\n",
    )?;
    let sink = NoopSink::new();
    use ErofsCompression::*;
    for (bs, codec) in [
        (1024, None),
        (4096, None),
        (4096, Lz4),
        (4096, Lz4hc),
        (4096, Deflate),
        (4096, Zstd),
    ] {
        let lz4 = codec == Lz4;
        let root = base.join(format!("{bs}-{codec:?}"));
        let path = root.join("out.img");
        let opts = ErofsPackOptions {
            block_size: bs,
            volume_name: "vendor".into(),
            uuid: [5; 16],
            build_time: 12345,
            lz4,
        };
        let info = if matches!(codec, None | Lz4) {
            pack_erofs_builtin(&src, &path, &cfg, "vendor", &opts, &sink)?
        } else {
            pack_erofs_builtin(
                &src,
                &path,
                &cfg,
                "vendor",
                opts.with_compression(codec),
                &sink,
            )?
        };
        assert_eq!(info, inspect_erofs(&path)?);
        assert_eq!(info.volume_name, "vendor");
        assert_eq!(info.uuid, [5; 16]);
        assert_eq!(info.build_time, 12345);
        assert_eq!(info.feature_incompat & 1, u32::from(codec != None));
        if codec == Zstd {
            let image = fs::read(&path)?;
            let offset = image
                .windows(4)
                .position(|v| v == [0x28, 0xb5, 0x2f, 0xfd])
                .expect("Zstd frame");
            assert_eq!(
                zstd::zstd_safe::get_frame_content_size(&image[offset..]).expect("valid frame"),
                Some(65536)
            );
        }
        let out = root.join("out");
        let stats = extract_erofs(&path, &out, &root, "vendor", &sink)?;
        assert_eq!((stats.files, stats.dirs, stats.symlinks), (3, 3, 1));
        assert_eq!(fs::read(out.join("bin/sub/app"))?, data);
        assert_eq!(fs::read(out.join("a+b.txt"))?, b"inline me");
        assert!(fs::read(out.join("zero"))?.is_empty());
        #[cfg(unix)]
        assert_eq!(fs::read_link(out.join("link"))?, Path::new("bin/sub/app"));
        #[cfg(windows)]
        assert_eq!(fs::read(out.join("link"))?, fs::read(src.join("link"))?);
        let entries = fs::read_to_string(root.join("vendor_fs_config"))?;
        assert!(entries.contains("vendor/bin/sub/app 100123 2000 4755 capabilities=0x100001234\n"));
        assert!(entries.contains("vendor/link 0 0 0777 bin/sub/app\n"));
        let ctx = fs::read_to_string(root.join("vendor_file_contexts"))?;
        assert!(ctx.contains("/vendor/bin/sub/app u:object_r:app_exec:s0\n"));
        assert!(ctx.contains("/vendor/a\\+b\\.txt u:object_r:vendor_file:s0\n"));
        assert_eq!(
            fs::read_to_string(root.join("vendor_size.txt"))?,
            fs::metadata(&path)?.len().to_string()
        );
    }
    Ok(())
}

#[test]
fn zstd_binary_roundtrip_with_bounded_window() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let src = base.join("src");
    fs::create_dir(&src)?;
    let data = (0..=255u8).collect::<Vec<_>>().repeat(2048);
    fs::write(src.join("module.ko"), &data)?;
    let sink = NoopSink::new();
    // Exercise frames larger than the window as well as single-segment frames.
    for bs in [4096, 8192] {
        let opts = ErofsPackOptions {
            block_size: bs,
            ..Default::default()
        };
        let plain = base.join(format!("plain-{bs}.img"));
        let packed = base.join(format!("zstd-{bs}.img"));
        pack_erofs_builtin(&src, &plain, base, "vendor", &opts, &sink)?;
        let opts = opts.with_compression(ErofsCompression::Zstd);
        pack_erofs_builtin(&src, &packed, base, "vendor", &opts, &sink)?;
        let image = fs::read(&packed)?;
        assert!(image.len() as u64 * 4 < fs::metadata(plain)?.len());
        assert_eq!(image[1024 + 131], 6);
        let first = &image[bs as usize..2 * bs as usize];
        let frame = &first[first.iter().position(|&b| b != 0).expect("frame")..];
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(frame).expect("valid frame"),
            Some(u64::from(bs) * 16)
        );
        assert_eq!(frame[4] & 4, 0, "unexpected content checksum");
        if frame[4] & 0x20 == 0 {
            assert!(frame[5] <= 48, "window exceeds 64 KiB");
        } else {
            assert!(bs * 16 <= 65536);
        }
        let out = base.join(format!("out-{bs}"));
        extract_erofs(&packed, &out, base, "vendor", &sink)?;
        assert_eq!(fs::read(out.join("module.ko"))?, data);
    }
    Ok(())
}
#[test]
fn sorted_multiblock_directories_and_invalid_image() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let src = root.join("src");
    fs::create_dir(&src)?;
    for i in (0..55).rev() {
        fs::write(src.join(format!("file_with_long_name_{i}")), [i])?;
    }
    let sink = NoopSink::new();
    let path = root.join("dir.img");
    let opts = ErofsPackOptions {
        block_size: 1024,
        ..Default::default()
    };
    let info = pack_erofs_builtin(&src, &path, root, "system", &opts, &sink)?;
    let mut bytes = fs::read(&path)?;
    let inode = info.meta_blkaddr as usize * 1024 + info.root_nid as usize * 32;
    let addr = Le::read_u32(&bytes[inode + 16..]) as usize * 1024;
    let size = Le::read_u64(&bytes[inode + 8..]) as usize;
    assert!(size > 1024);
    let mut names = vec![];
    for block in bytes[addr..addr + size].chunks(1024) {
        let end = Le::read_u16(&block[8..]) as usize;
        for p in (0..end).step_by(12) {
            let start = Le::read_u16(&block[p + 8..]) as usize;
            let stop = if p + 12 == end {
                block.len()
            } else {
                Le::read_u16(&block[p + 20..]) as usize
            };
            names.push(
                String::from_utf8_lossy(&block[start..stop])
                    .trim_end_matches('\0')
                    .to_owned(),
            );
        }
    }
    assert!(names.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(
        extract_erofs(&path, &root.join("out"), root, "system", &sink)?.files,
        55
    );
    let token = CancelToken::new();
    token.cancel();
    assert!(pack_erofs_builtin(
        &src,
        &path,
        root,
        "system",
        &opts,
        &NoopSink::with_token(token)
    )
    .is_err());
    assert_eq!(fs::read(&path)?, bytes);
    bytes[1028] ^= 1;
    fs::write(&path, &bytes)?;
    assert!(inspect_erofs(&path).is_err());
    bytes[1028] ^= 1;
    bytes[addr + 24..addr + 32].fill(0xff);
    fs::write(&path, &bytes)?;
    assert!(extract_erofs(&path, &root.join("bad"), root, "system", &sink).is_err());
    fs::write(&path, &bytes[..1152])?;
    assert!(inspect_erofs(&path).is_err());
    Ok(())
}
#[test]
fn patch_preserves_rules_infers_and_deduplicates() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let src = root.join("src");
    fs::create_dir_all(src.join("bin"))?;
    fs::create_dir_all(src.join("etc"))?;
    for name in ["bin/run", "bin/old", "etc/a+b[1].txt", "other"] {
        fs::write(src.join(name), [])?;
    }
    marker(&src.join("alias"), "bin/run")?;
    let cfg = root.join("cfg");
    fs::write(&cfg, "system/bin/old 1 2 0750\nsystem/bin/old 1 2 0750\n")?;
    let report = patch_fs_config(&src, &cfg, "system")?;
    assert_eq!(
        (report.kept, report.added, report.duplicates_removed),
        (1, 7, 1)
    );
    let text = fs::read_to_string(&cfg)?;
    assert!(text.contains("system/bin/run 0 2000 0755\n"));
    assert!(text.contains("system/alias 0 0 0644 bin/run\n"));
    assert!(text.contains("system/etc 0 0 0755\n"));
    assert!(text.contains("system/other 0 0 0644\n"));
    assert_eq!(patch_fs_config(&src, &cfg, "system")?.added, 0);
    assert_eq!(fs::read_to_string(&cfg)?, text);
    let contexts = root.join("ctx");
    fs::write(&contexts,"/system/bin/old u:object_r:bin:s0\n/system/bin/old u:object_r:bin:s0\n/system/etc u:object_r:etc:s0\n")?;
    let extra = HashMap::from([("other$".to_owned(), "u:object_r:extra:s0".to_owned())]);
    assert_eq!(
        patch_file_contexts(&src, &contexts, "system", Some(&extra))?.duplicates_removed,
        1
    );
    let text = fs::read_to_string(&contexts)?;
    assert!(text.contains("/system/bin/run u:object_r:bin:s0\n"));
    assert!(text.contains("/system/etc/a\\+b\\[1\\]\\.txt u:object_r:etc:s0\n"));
    assert!(text.contains("/system/other u:object_r:extra:s0\n"));
    assert_eq!(
        patch_file_contexts(&src, &contexts, "system", Some(&extra))?.added,
        0
    );
    assert_eq!(fs::read_to_string(&contexts)?, text);
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_repair_is_idempotent_and_does_not_change_hardlink() -> CkResult<()> {
    use std::os::windows::fs::MetadataExt;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let dir = root.join("links");
    fs::create_dir(&dir)?;
    let link = dir.join("link");
    marker(&link, "中文/target")?;
    let copy = root.join("copy");
    fs::hard_link(&link, &copy)?;
    assert_eq!(repair_windows_symlinks(&dir)?, 1);
    assert_eq!(repair_windows_symlinks(&dir)?, 0);
    assert_eq!(fs::metadata(&link)?.file_attributes() & 4, 4);
    assert_eq!(fs::metadata(&copy)?.file_attributes() & 4, 0);
    assert_eq!(fs::read(&link)?, fs::read(&copy)?);
    fs::write(dir.join("bad"), b"!<symlink>no")?;
    assert!(repair_windows_symlinks(&dir).is_err());
    Ok(())
}

#[test]
fn long_prefixes_resolve_shared_and_inline_security_attributes() -> CkResult<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let path = base.join("prefix.img");
    let mut b = vec![0; 4096 * 4];
    let sb = &mut b[1024..];
    Le::write_u32(sb, 0xe0f5e1e2);
    sb[12] = 12;
    Le::write_u16(&mut sb[14..], 1);
    Le::write_u64(&mut sb[16..], 1);
    Le::write_u32(&mut sb[36..], 4);
    Le::write_u32(&mut sb[40..], 1);
    Le::write_u32(&mut sb[44..], 2);
    Le::write_u32(&mut sb[80..], 0x40);
    sb[91] = 2;
    Le::write_u32(&mut sb[92..], 12288 / 4);
    // Records start on 4-byte boundaries. Their length includes the base index.
    b[12288..12296].copy_from_slice(b"\x04\0\x06sel\0\0");
    b[12296..12309].copy_from_slice(b"\x0b\0\x06capability");
    let root = &mut b[4096 + 32..];
    Le::write_u16(&mut root[2..], 8);
    Le::write_u16(&mut root[4..], 0x41ed);
    root[36] = 1;
    root[48..52].copy_from_slice(&[0, 0x81, 20, 0]);
    Le::write_u32(&mut root[52..], 0x02000001);
    Le::write_u32(&mut root[56..], 42);
    let label = b"u:object_r:system_file:s0\0";
    let ea = &mut b[8192..];
    ea[..4].copy_from_slice(&[4, 0x80, label.len() as u8, 0]);
    ea[4..8].copy_from_slice(b"inux");
    ea[8..8 + label.len()].copy_from_slice(label);
    for packed in [false, true] {
        if packed {
            Le::write_u32(&mut b[1024 + 80..], 0x60);
            Le::write_u32(&mut b[1024 + 92..], 0);
            Le::write_u64(&mut b[1024 + 96..], 8);
            let inode = &mut b[4096 + 8 * 32..];
            Le::write_u16(&mut inode[4..], 0x81a4);
            Le::write_u32(&mut inode[8..], 21);
            Le::write_u32(&mut inode[16..], 3);
        }
        fs::write(&path, &b)?;
        extract_erofs(
            &path,
            &base.join(packed.to_string()),
            base,
            "p",
            &NoopSink::new(),
        )?;
        assert_eq!(
            fs::read_to_string(base.join("p_file_contexts"))?,
            "/p u:object_r:system_file:s0\n"
        );
        assert_eq!(
            fs::read_to_string(base.join("p_fs_config"))?,
            "p 0 0 0755 capabilities=0x2a\n"
        );
    }
    b[8193] = 0x82;
    fs::write(&path, &b)?;
    assert!(extract_erofs(&path, &base.join("bad"), base, "p", &NoopSink::new()).is_err());
    b[8193] = 0x80;
    Le::write_u32(&mut b[1024 + 92..], u32::MAX);
    for plain in [false, true] {
        Le::write_u32(&mut b[1024 + 8..], if plain { 0x10 } else { 0 });
        fs::write(&path, &b)?;
        assert!(inspect_erofs(&path).is_err());
    }
    Ok(())
}

#[test]
fn compact_chunk_indexes_and_shared_security_attr() -> CkResult<()> {
    // One compact directory with inline dirents, one chunked file with a hole.
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let path = root.join("compact.img");
    let mut b = vec![0u8; 4096 * 4];
    let sb = &mut b[1024..];
    Le::write_u32(sb, 0xe0f5e1e2);
    sb[12] = 12;
    Le::write_u16(&mut sb[14..], 1);
    Le::write_u64(&mut sb[16..], 2);
    Le::write_u32(&mut sb[36..], 4);
    Le::write_u32(&mut sb[40..], 1);
    Le::write_u32(&mut sb[44..], 2);
    Le::write_u32(&mut sb[80..], 4);
    let dir = &mut b[4096 + 32..];
    Le::write_u16(dir, 4);
    Le::write_u16(&mut dir[4..], 0x41ed);
    Le::write_u32(&mut dir[8..], 43);
    for (i, (nid, off, kind)) in [(1, 36, 2), (1, 37, 2), (4, 39, 1)].into_iter().enumerate() {
        let e = &mut dir[32 + i * 12..];
        Le::write_u64(e, nid);
        Le::write_u16(&mut e[8..], off);
        e[10] = kind;
    }
    dir[68..75].copy_from_slice(b"...file");
    let inode = &mut b[4096 + 128..];
    Le::write_u16(inode, 8);
    Le::write_u16(&mut inode[2..], 2);
    Le::write_u16(&mut inode[4..], 0x81a4);
    Le::write_u32(&mut inode[8..], 4112);
    Le::write_u32(&mut inode[16..], 0x10020);
    inode[36] = 1;
    Le::write_u32(&mut inode[44..], 1);
    Le::write_u32(&mut inode[52..], 3);
    Le::write_u32(&mut inode[60..], u32::MAX);
    let ea = &mut b[8192 + 4..];
    let label = b"u:object_r:file:s0\0";
    ea[0] = 7;
    ea[1] = 6;
    Le::write_u16(&mut ea[2..], label.len() as u16);
    ea[4..11].copy_from_slice(b"selinux");
    ea[11..11 + label.len()].copy_from_slice(label);
    b[12288..].fill(77);
    fs::write(&path, b)?;
    extract_erofs(&path, &root.join("out"), root, "p", &NoopSink::new())?;
    let file = fs::read(root.join("out/file"))?;
    assert_eq!(file.len(), 4112);
    assert!(file[..4096].iter().all(|v| *v == 77));
    assert_eq!(&file[4096..], &[0; 16]);
    assert_eq!(
        fs::read_to_string(root.join("p_file_contexts"))?,
        "/p/file u:object_r:file:s0\n"
    );
    Ok(())
}

#[test]
fn mixed_plain_and_compressed_pclusters() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let src = base.join("src");
    fs::create_dir(&src)?;
    let mut data = vec![0; 32768];
    let mut state = 73u32;
    for _ in 0..8192 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        data.extend_from_slice(&state.to_le_bytes());
    }
    data.extend([8; 6001]);
    fs::write(src.join("mixed"), &data)?;
    let path = base.join("test.img");
    let sink = NoopSink::new();
    for codec in [
        ErofsCompression::Lz4,
        ErofsCompression::Lz4hc,
        ErofsCompression::Deflate,
        ErofsCompression::Zstd,
    ] {
        let options = ErofsPackOptions::default().with_compression(codec);
        let info = pack_erofs_builtin(&src, &path, base, "p", &options, &sink)?;
        assert_ne!(info.feature_incompat & 1, 0);
        let out = base.join(format!("{codec:?}"));
        extract_erofs(&path, &out, base, "p", &sink)?;
        assert_eq!(fs::read(out.join("mixed"))?, data);
    }
    for level in [0, 13] {
        let mut opts = ErofsPackOptions::default().with_compression(ErofsCompression::Lz4hc);
        opts.lz4hc_level = level;
        assert!(pack_erofs_builtin(&src, &path, base, "p", &opts, &sink).is_err());
    }
    Ok(())
}
