use ck_common::{CkResult, NoopSink};
use ck_fs::{extract_ext4, inspect_ext4, pack_ext4_builtin, resize_ext4, Ext4PackOptions};
use std::{fs, path::Path};

fn link(path: &Path, target: &str) -> CkResult<()> {
    let mut raw = b"!<symlink>\xff\xfe".to_vec();
    raw.extend(target.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    fs::write(path, raw)?;
    Ok(())
}

#[test]
fn android_metadata_and_symlinks_survive_resize() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let src = base.join("src");
    fs::create_dir_all(src.join("bin/sub"))?;
    let data = (0..70001u32).flat_map(u32::to_le_bytes).collect::<Vec<_>>();
    fs::write(src.join("bin/sub/app"), &data)?;
    fs::write(src.join("empty"), [])?;
    let long = format!("/vendor/{}/app", "dir/".repeat(30));
    link(&src.join("alias"), "bin/sub/app")?;
    link(&src.join("long"), &long)?;
    let rules=format!("vendor 0 0 0755\nvendor/alias 0 0 0777 bin/sub/app\nvendor/bin 0 2000 0755\nvendor/bin/sub 0 2000 0755\nvendor/bin/sub/app 123456 98765 4755 capabilities=0x100000012\nvendor/empty 5 6 0600\nvendor/long 0 0 0777 {long}\nvendor/lost+found 0 0 0700\n");
    fs::write(base.join("vendor_fs_config"), &rules)?;
    let label = format!("u:object_r:{}:s0", "x".repeat(160));
    let contexts=format!("/vendor u:object_r:vendor_file:s0\n/vendor/bin/sub/app u:object_r:vendor_exec:s0\n/vendor/long {label}\n");
    fs::write(base.join("vendor_file_contexts"), &contexts)?;
    let path = base.join("ext.img");
    let sink = NoopSink::new();
    let mut opts = Ext4PackOptions {
        volume_name: Some("custom".into()),
        mount_point: "/vendor".into(),
        size_bytes: Some(4 << 20),
        uuid: Some([19; 16]),
        timestamp: Some(1700000000),
        ..Default::default()
    };
    let info = pack_ext4_builtin(&src, &path, base, "vendor", &opts, &sink)?;
    assert_eq!(inspect_ext4(&path)?, info);
    assert_eq!(info.volume_name, "custom");
    assert_eq!(info.last_mounted, "/vendor");
    assert_eq!(info.uuid, [19; 16]);
    assert_eq!(
        (info.blocks_count, info.inode_size, info.block_size),
        (1024, 256, 4096)
    );
    assert_eq!(info.feature_compat & 4, 0);
    assert_eq!(info.feature_incompat & 0x42, 0x42);
    assert_eq!(info.feature_ro_compat & 0x78, 0x78);
    for mb in [4, 8, 2] {
        let size = mb << 20;
        assert_eq!(resize_ext4(&path, size, &sink)?, size);
        assert_eq!(inspect_ext4(&path)?.blocks_count * 4096, size);
        let dir = base.join(mb.to_string());
        let out = dir.join("files");
        let result = extract_ext4(&path, &out, &dir, "vendor", &sink)?;
        assert_eq!((result.files, result.dirs, result.symlinks), (2, 4, 2));
        assert!(out.join("lost+found").is_dir());
        assert!(fs::read(out.join("empty"))?.is_empty());
        assert_eq!(fs::read(out.join("bin/sub/app"))?, data);
        assert_eq!(fs::read_to_string(dir.join("vendor_fs_config"))?, rules);
        assert_eq!(
            fs::read_to_string(dir.join("vendor_file_contexts"))?,
            contexts
        );
        assert_eq!(
            fs::read_to_string(dir.join("vendor_size.txt"))?,
            size.to_string()
        );
        for (name, target) in [("alias", "bin/sub/app"), ("long", long.as_str())] {
            #[cfg(windows)]
            {
                let _ = target;
                assert_eq!(fs::read(out.join(name))?, fs::read(src.join(name))?);
            }
            #[cfg(unix)]
            assert_eq!(fs::read_link(out.join(name))?, Path::new(target));
        }
    }
    let before = fs::read(&path)?;
    opts.size_bytes = Some(8 * 4096);
    assert!(pack_ext4_builtin(&src, &path, base, "vendor", &opts, &sink).is_err());
    assert_eq!(before, fs::read(&path)?);
    Ok(())
}

#[test]
fn multiblock_directory_and_sparse_backups() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let src = root.join("src");
    fs::create_dir_all(src.join("lost+found"))?;
    fs::write(src.join("lost+found/kept"), b"kept")?;
    for i in 0..155 {
        fs::write(
            src.join(format!("very-long-directory-entry-{i}")),
            i.to_string(),
        )?;
    }
    let path = root.join("image");
    let sink = NoopSink::new();
    let options = Ext4PackOptions {
        size_bytes: Some(132 << 20),
        ..Default::default()
    };
    let info = pack_ext4_builtin(&src, &path, root, "system", &options, &sink)?;
    assert_eq!(info.blocks_count, 132 * 256);
    let out = root.join("out");
    assert_eq!(extract_ext4(&path, &out, root, "system", &sink)?.files, 156);
    assert_eq!(fs::read(out.join("lost+found/kept"))?, b"kept");
    assert_eq!(fs::read(out.join("very-long-directory-entry-99"))?, b"99");
    Ok(())
}
