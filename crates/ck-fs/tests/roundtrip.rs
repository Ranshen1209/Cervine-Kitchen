use byteorder::{ByteOrder, LittleEndian as Le};
use ck_common::{CkResult, NoopSink};
use ck_fs::{
    extract_erofs, extract_ext4, pack_erofs_builtin, pack_ext4_builtin, patch_file_contexts,
    patch_fs_config, ErofsPackOptions, Ext4PackOptions,
};
use std::{collections::HashMap, fs, path::Path};

#[derive(Clone, Copy)]
enum Format {
    Ext4,
    Erofs,
}
use Format::*;

impl Format {
    fn pack(self, src: &Path, image: &Path, cfg: &Path) -> CkResult<()> {
        let sink = NoopSink::new();
        match self {
            Ext4 => {
                pack_ext4_builtin(
                    src,
                    image,
                    cfg,
                    "system",
                    &Ext4PackOptions::default(),
                    &sink,
                )?;
            }
            Erofs => {
                pack_erofs_builtin(
                    src,
                    image,
                    cfg,
                    "system",
                    &ErofsPackOptions::default(),
                    &sink,
                )?;
            }
        }
        Ok(())
    }

    fn extract(self, image: &Path, out: &Path, cfg: &Path) -> CkResult<()> {
        let extract = match self {
            Ext4 => extract_ext4,
            Erofs => extract_erofs,
        };
        extract(image, out, cfg, "system", &NoopSink::new())?;
        Ok(())
    }

    // Decode the packers' single-block root directory and on-disk link
    // counters independently of the extraction code.
    fn root_links(self, b: &[u8]) -> HashMap<String, (u64, u32)> {
        let mut result = HashMap::new();
        let sb = &b[1024..];
        match self {
            Ext4 => {
                let table = Le::read_u32(&b[4096 + 8..]) as usize * 4096;
                let inode = |id: usize| &b[table + (id - 1) * 256..];
                let start = Le::read_u32(&inode(2)[60..]) as usize * 4096;
                let mut at = start;
                while at < start + 4096 {
                    let id = Le::read_u32(&b[at..]);
                    let name = &b[at + 8..at + 8 + b[at + 6] as usize];
                    let count = Le::read_u16(&inode(id as usize)[26..]);
                    result.insert(
                        String::from_utf8_lossy(name).into_owned(),
                        (id.into(), count.into()),
                    );
                    at += Le::read_u16(&b[at + 4..]) as usize;
                }
            }
            Erofs => {
                let table = Le::read_u32(&sb[40..]) as usize * 4096;
                let inode = |nid: u64| &b[table + nid as usize * 32..];
                let root = inode(Le::read_u16(&sb[14..]).into());
                let start = Le::read_u32(&root[16..]) as usize * 4096;
                let dir = &b[start..start + Le::read_u64(&root[8..]) as usize];
                let first = Le::read_u16(&dir[8..]) as usize;
                for at in (0..first).step_by(12) {
                    let id = Le::read_u64(&dir[at..]);
                    let begin = Le::read_u16(&dir[at + 8..]) as usize;
                    let end = if at + 12 == first {
                        dir.len()
                    } else {
                        Le::read_u16(&dir[at + 20..]) as usize
                    };
                    let count = Le::read_u32(&inode(id)[44..]);
                    result.insert(
                        String::from_utf8_lossy(&dir[begin..end]).into_owned(),
                        (id, count),
                    );
                }
            }
        }
        result
    }
}

fn hardlink_roundtrip(format: Format) -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path();
    let mut src = base.join("src");
    let image = base.join("test.img");
    fs::create_dir_all(src.join("sub"))?;
    fs::write(src.join("a"), "payload")?;
    fs::hard_link(src.join("a"), src.join("b"))?;
    fs::hard_link(src.join("a"), base.join("outside"))?;
    fs::write(src.join("c"), "payload")?;
    fs::write(src.join("sub/item"), "after alias")?;
    for round in 0..2 {
        format.pack(&src, &image, base)?;
        let links = format.root_links(&fs::read(&image)?);
        assert_eq!(links["a"], links["b"]);
        assert_eq!(links["a"].1, 2);
        assert_ne!(links["a"].0, links["c"].0);
        assert_eq!(links["c"].1, 1);
        src = base.join(format!("out{round}"));
        format.extract(&image, &src, base)?;
        assert_eq!(fs::read(src.join("sub/item"))?, b"after alias");
        assert_eq!(fs::read(src.join("a"))?, b"payload");
        fs::write(src.join("b"), "changed")?;
        assert_eq!(fs::read(src.join("a"))?, b"changed");
        assert_eq!(fs::read(src.join("c"))?, b"payload");
        fs::write(src.join("a"), "payload")?;
    }
    Ok(())
}

#[test]
fn ext4_hardlink_roundtrip() -> CkResult<()> {
    hardlink_roundtrip(Ext4)
}

#[test]
fn erofs_hardlink_roundtrip() -> CkResult<()> {
    hardlink_roundtrip(Erofs)
}

#[test]
fn stale_symlink_rule_cannot_replace_regular_file_or_its_label() -> CkResult<()> {
    for format in [Ext4, Erofs] {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let src = base.join("src");
        let out = base.join("out");
        let image = base.join("test.img");
        fs::create_dir_all(src.join("bin"))?;
        fs::write(src.join("bin/app"), "keep these bytes")?;
        fs::write(
            base.join("system_fs_config"),
            "system/bin/app 1 2 0755 old-target\n",
        )?;
        let ctx = base.join("system_file_contexts");
        fs::write(&ctx, "/system/bin/app -l link_label\n/system/bin/app -- u:object_r:app_exec:s0\n/system/bin -d dir_label\n")?;
        patch_file_contexts(&src, &ctx, "system", None)?;
        assert!(!fs::read_to_string(&ctx)?.contains("/system/bin/app u:"));
        format.pack(&src, &image, base)?;
        format.extract(&image, &out, base)?;
        assert!(fs::symlink_metadata(out.join("bin/app"))?.is_file());
        assert_eq!(fs::read(out.join("bin/app"))?, b"keep these bytes");
        let labels = fs::read_to_string(ctx)?;
        assert!(labels.contains("/system/bin/app u:object_r:app_exec:s0\n"));
        assert!(labels.contains("/system/bin dir_label\n"));
        assert!(fs::read_to_string(base.join("system_fs_config"))?
            .contains("system/bin/app 1 2 0755\n"));
    }
    Ok(())
}

#[test]
fn nonstandard_capabilities_survive_extract_patch_and_repack() -> CkResult<()> {
    let v2 = [0x02000000u32, 1, 2, 0, 0];
    let v3 = [0x03000001u32, 4, 8, 16, 32, 123456];
    let rules = "system/v2 0 0 0755 capabilities=raw:0000000201000000020000000000000000000000\n\
                 system/v3 0 0 0755 capabilities=raw:010000030400000008000000100000002000000040e20100\n";
    for format in [Ext4, Erofs] {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let mut src = base.join("src");
        fs::create_dir(&src)?;
        fs::write(src.join("v2"), [])?;
        fs::write(src.join("v3"), [])?;
        let cfg = base.join("system_fs_config");
        let image = base.join("caps.img");
        fs::write(&cfg, rules)?;
        for round in 0..2 {
            format.pack(&src, &image, base)?;
            let bytes = fs::read(&image)?;
            for words in [v2.as_slice(), v3.as_slice()] {
                let raw: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
                assert!(bytes.windows(raw.len()).any(|w| w == raw));
            }
            src = base.join(format!("out{round}"));
            fs::remove_file(&cfg)?;
            format.extract(&image, &src, base)?;
            patch_fs_config(&src, &cfg, "system")?;
            assert!(fs::read_to_string(&cfg)?.contains(rules));
        }
    }
    Ok(())
}
