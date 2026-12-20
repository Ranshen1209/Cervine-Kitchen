use ck_common::{remove_dir_all_safe, to_long_path, CkResult, NoopSink};
use ck_fs::{
    extract_erofs, extract_ext4, pack_erofs_builtin, pack_ext4_builtin, patch_file_contexts,
    patch_fs_config, repair_windows_symlinks, ErofsPackOptions, Ext4PackOptions,
};
use std::fs;

#[test]
fn long_paths_and_literal_android_names_survive_patch_and_repack() -> CkResult<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path().join("workspace".repeat(9));
    let src = base.join("source");
    let nested = format!("etc/{}/{}/icons", "a".repeat(84), "b".repeat(84));
    let icons = to_long_path(&src.join(&nested));
    assert!(icons.as_os_str().len() > 260);
    fs::create_dir_all(&icons)?;
    let names = [
        "com.google.android.apps.nbu.",
        "com.google.android.apps.nbu",
        "trailing ",
        "CON",
        "NUL.txt",
        "COM1",
        "LPT9",
    ];
    for name in names {
        fs::write(icons.join(name), name)?;
    }
    let mut marker = b"!<symlink>\xff\xfe".to_vec();
    marker.extend("CON".encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    fs::write(icons.join("alias."), &marker)?;

    let sink = NoopSink::new();
    let deep = base.join(&nested);
    let config = deep.join("config.");
    let image = deep.join("system.img");
    let mut source = src;
    for (round, erofs) in [true, false, true].into_iter().enumerate() {
        let out = base.join(format!("out{round}"));
        let summary = if erofs {
            pack_erofs_builtin(
                &source,
                &image,
                &config,
                "system",
                &ErofsPackOptions::default(),
                &sink,
            )?;
            extract_erofs(&image, &out, &config, "system", &sink)?
        } else {
            pack_ext4_builtin(
                &source,
                &image,
                &config,
                "system",
                &Ext4PackOptions::default(),
                &sink,
            )?;
            extract_ext4(&image, &out, &config, "system", &sink)?
        };
        assert_eq!((summary.files, summary.symlinks), (names.len(), 1));
        let icons = to_long_path(&out.join(&nested));
        for name in names {
            assert_eq!(fs::read(icons.join(name))?, name.as_bytes());
        }
        #[cfg(windows)]
        assert_eq!(fs::read(icons.join("alias."))?, marker);
        #[cfg(unix)]
        assert_eq!(
            fs::read_link(icons.join("alias."))?,
            std::path::Path::new("CON")
        );
        assert_eq!(repair_windows_symlinks(&out)?, 0);
        let cfg = config.join("system_fs_config");
        let ctx = config.join("system_file_contexts");
        assert_eq!(patch_fs_config(&out, &cfg, "system")?.added, 0);
        let report = patch_file_contexts(&out, &ctx, "system", None)?;
        // EXT4 adds lost+found to the tree on the second pass.
        assert_eq!(
            report.added,
            [summary.files + summary.dirs + summary.symlinks, 1, 0][round]
        );
        let rules = fs::read_to_string(to_long_path(&cfg))?;
        let labels = fs::read_to_string(to_long_path(&ctx))?;
        for name in names {
            let key = format!("system/{nested}/{name}");
            assert!(rules.contains(&format!("{} 0 0 0644\n", key.replace(' ', "_"))));
            let literal = key.replace('.', r"\.").replace(' ', r"\x20");
            assert!(labels.contains(&format!("/{literal} u:object_r:system_file:s0\n")));
        }
        source = out;
    }
    remove_dir_all_safe(&base)?;
    Ok(())
}
