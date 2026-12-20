use ck_android_ffi::{FfiError, FfiProgressCallback, KitchenBridge};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Arc};
use tempfile::{tempdir, TempDir};

fn parse(result: Result<String, FfiError>) -> Value {
    serde_json::from_str(&result.unwrap()).unwrap()
}

fn path(p: impl AsRef<Path>) -> String {
    p.as_ref().display().to_string()
}

fn open(dir: &TempDir) -> Arc<KitchenBridge> {
    KitchenBridge::new(
        path(dir.path().join("work")),
        path(dir.path().join("prefs/kitchen.json")),
        0,
    )
    .unwrap()
}

fn project() -> (TempDir, Arc<KitchenBridge>) {
    let dir = tempdir().unwrap();
    let bridge = open(&dir);
    bridge.create_project_json("rom".into()).unwrap();
    (dir, bridge)
}

#[derive(Default)]
struct Events {
    progress: Mutex<Vec<(String, u64, u64, String)>>,
    logs: Mutex<Vec<(String, String)>>,
}

impl FfiProgressCallback for Events {
    fn on_progress(&self, stage: String, current: u64, total: u64, message: String) {
        self.progress.lock().push((stage, current, total, message));
    }
    fn on_log(&self, level: String, message: String) {
        self.logs.lock().push((level, message));
    }
}

#[test]
fn settings_persist_and_workspace_cannot_be_redirected() {
    let dir = tempdir().unwrap();
    let bridge = open(&dir);
    assert_eq!(bridge.engine_version(), env!("CARGO_PKG_VERSION"));
    let settings = parse(bridge.get_settings_json());
    assert!((2..=4).contains(&settings["threads"].as_u64().unwrap()));
    assert_eq!(bridge.set_thread_limit(50).unwrap(), 16);
    assert_eq!(parse(bridge.get_settings_json())["threads"], 16);
    let patched = parse(bridge.update_settings_json(r#"{"threads":3,"autoUnpack":true}"#.into()));
    assert_eq!(patched["threads"], 3);
    assert_eq!(parse(open(&dir).get_settings_json()), patched);
    assert!(matches!(
        bridge.update_settings_json(r#"{"workRoot":"elsewhere"}"#.into()),
        Err(FfiError::InvalidInput { .. })
    ));
    assert!(matches!(
        bridge.update_settings_json("[".into()),
        Err(FfiError::InvalidInput { .. })
    ));
    assert!(parse(bridge.list_toolchains_json())
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["name"] == "erofs"));
}

#[test]
fn project_lifecycle_and_storage_stats() {
    let (_dir, b) = project();
    assert!(matches!(
        b.create_project_json("..".into()),
        Err(FfiError::InvalidInput { .. })
    ));
    assert!(matches!(
        b.select_project("absent".into()),
        Err(FfiError::NotFound { .. })
    ));
    assert_eq!(parse(b.create_project_json("beta".into()))["name"], "beta");
    assert_eq!(b.select_project("rom".into()).unwrap(), "rom");
    assert_eq!(
        parse(b.rename_project_json("rom".into(), "alpha".into()))["name"],
        "alpha"
    );
    let all = parse(b.list_projects_json());
    assert_eq!(all["activeProject"], "alpha");
    assert_eq!(all["projects"][0]["name"], "alpha");
    b.write_text_file("alpha".into(), "config/test".into(), "abc".into())
        .unwrap();
    let stats = parse(b.workspace_storage_stats_json());
    assert_eq!(stats["workRoot"], parse(b.get_settings_json())["workRoot"]);
    assert_eq!(stats["projectCount"], 2);
    assert_eq!(stats["usedBytes"], 3);
    #[cfg(not(unix))]
    assert_eq!(
        (
            stats["totalBytes"].as_u64(),
            stats["availableBytes"].as_u64()
        ),
        (Some(0), Some(0))
    );
    #[cfg(unix)]
    assert!(
        stats["totalBytes"].as_u64().unwrap() > 0
            && stats["availableBytes"].as_u64().unwrap() <= stats["totalBytes"].as_u64().unwrap()
    );
    assert_eq!(
        parse(b.get_project_summary_json("alpha".into()))["totalBytes"],
        3
    );
    b.delete_project("alpha".into()).unwrap();
    assert!(parse(b.list_projects_json())["activeProject"].is_null());
    assert_eq!(parse(b.workspace_storage_stats_json())["projectCount"], 1);
}

#[test]
fn editor_limits_sorted_entries_traversal_and_split_outputs() {
    let (dir, b) = project();
    let root = dir.path().join("work/rom");
    let write = |rel: &str, data: &str| b.write_text_file("rom".into(), rel.into(), data.into());
    write("system/etc/z", "z").unwrap();
    write("system/etc/a", "old").unwrap();
    write("system/etc/a", "中文").unwrap();
    let entries = parse(b.list_dir_entries_json("rom".into(), "system/etc".into()));
    assert_eq!(
        entries[0],
        json!({"name":"a","relPath":"system/etc/a","isDir":false,"sizeBytes":6,"isSymlink":false,"symlinkTarget":null})
    );
    assert_eq!(entries[1]["name"], "z");
    let read = |limit| b.read_text_file("rom".into(), "system/etc/a".into(), limit);
    for bad in ["a\0b", "a\u{1b}b", &"中".repeat(175_000)] {
        assert!(write("system/etc/a", bad).is_err());
        fs::write(root.join("system/etc/binary.bin"), bad).unwrap();
        assert!(b
            .read_text_file("rom".into(), "system/etc/binary.bin".into(), u64::MAX)
            .is_err());
    }
    assert_eq!(read(6).unwrap(), "中文");
    assert!(matches!(read(5), Err(FfiError::InvalidInput { .. })));
    assert!(matches!(
        b.read_text_file("rom".into(), "missing".into(), 1),
        Err(FfiError::NotFound { .. })
    ));
    fs::write(root.join("bad"), [0xff]).unwrap();
    assert!(matches!(
        b.read_text_file("rom".into(), "bad".into(), 4),
        Err(FfiError::InvalidInput { .. })
    ));
    for rel in [
        "../escape",
        r"config\..\..\escape",
        "/absolute",
        r"\\server\file",
        r"C:\drive",
        "config/file:stream",
    ] {
        assert!(matches!(
            write(rel, "x"),
            Err(FfiError::InvalidInput { .. })
        ));
        assert!(matches!(
            b.list_dir_entries_json("rom".into(), rel.into()),
            Err(FfiError::InvalidInput { .. })
        ));
        assert!(matches!(
            b.read_text_file("rom".into(), rel.into(), 8),
            Err(FfiError::InvalidInput { .. })
        ));
        assert!(matches!(
            b.delete_workspace_entry("rom".into(), rel.into()),
            Err(FfiError::InvalidInput { .. })
        ));
    }
    for rel in ["", ".", "./"] {
        assert!(write(rel, "x").is_err());
        assert!(b.delete_workspace_entry("rom".into(), rel.into()).is_err());
    }
    assert!(b.list_dir_entries_json("../rom".into(), "".into()).is_err());
    b.update_settings_json(r#"{"projectStructure":"split"}"#.into())
        .unwrap();
    write("boot.img", "x").unwrap();
    write("system/nested.img", "private").unwrap();
    write("output/sub/rom.zip", "zip").unwrap();
    let files = parse(b.list_output_files_json("rom".into()));
    assert_eq!(files.as_array().unwrap().len(), 2);
    assert_eq!(files[0]["relPath"], "output/sub/rom.zip");
    assert_eq!(files[1]["relPath"], "boot.img");
    assert_eq!(
        Path::new(files[0]["absPath"].as_str().unwrap()),
        root.join("output/sub/rom.zip")
    );
    assert_eq!(files[0]["sizeBytes"], 3);
    assert!(files[0]["modifiedEpochSec"].as_u64().unwrap() > 0);
    b.delete_workspace_entry("rom".into(), "system".into())
        .unwrap();
    assert!(!root.join("system").exists());
}

#[test]
fn exact_partition_entry_and_filename_hint() {
    let (dir, b) = project();
    b.update_settings_json(r#"{"projectStructure":"split"}"#.into())
        .unwrap();
    let root = dir.path().join("work/rom");
    fs::create_dir_all(root.join("system")).unwrap();
    fs::create_dir_all(root.join("output")).unwrap();
    fs::write(root.join("system.img"), [0; 4096]).unwrap();
    fs::write(root.join("output/system.img"), [0; 8192]).unwrap();
    for (output, size) in [(false, 4096), (true, 8192)] {
        let result = parse(b.inspect_partition_entry_details_json(
            "rom".into(),
            "system.img".into(),
            output,
        ));
        assert_eq!(result["sizeBytes"], size);
    }
    b.delete_partition_entry("rom".into(), "system.img".into(), true)
        .unwrap();
    assert!(root.join("system.img").is_file());
    assert!(!root.join("output/system.img").exists());
    assert!(root.join("system").is_dir());
    let fd = root.join("42");
    fs::write(&fd, [0; 4096]).unwrap();
    let info =
        parse(b.inspect_file_with_name_json(path(fd), Some("system.new.dat.br".into()), false));
    assert_eq!(info["fileName"], "system.new.dat.br");
    assert_ne!(info["format"], "unknown");
}

#[test]
fn link_targets_are_never_opened_or_deleted() {
    let (dir, b) = project();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "safe").unwrap();
    let link = dir.path().join("work/rom/link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        // A junction needs no Windows Developer Mode or symlink privilege.
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J", "link", r"..\..\outside"])
            .current_dir(link.parent().unwrap())
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }
    let entries = parse(b.list_dir_entries_json("rom".into(), "".into()));
    let link_entry = entries
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "link")
        .expect("expected link entry");
    assert_eq!(link_entry["isSymlink"], true);
    assert!(link_entry["symlinkTarget"].is_string());
    assert!(b
        .list_dir_entries_json("rom".into(), "link".into())
        .is_err());
    assert!(b
        .read_text_file("rom".into(), "link/keep".into(), 10)
        .is_err());
    assert!(b
        .write_text_file("rom".into(), "link/keep".into(), "x".into())
        .is_err());
    assert!(b
        .delete_workspace_entry("rom".into(), "link/keep".into())
        .is_err());
    b.delete_workspace_entry("rom".into(), "link".into())
        .unwrap();
    assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "safe");
}

struct CancelOnLog(Arc<KitchenBridge>);
impl FfiProgressCallback for CancelOnLog {
    fn on_progress(&self, _: String, _: u64, _: u64, _: String) {}
    fn on_log(&self, _: String, _: String) {
        assert!(self.0.cancel_task("pack".into()));
    }
}

#[test]
fn erofs_round_trip_cancellation_cleanup_and_export() {
    let (dir, b) = project();
    let events = Arc::new(Events::default());
    let payload = "Cervine test\n".repeat(1024);
    let rel = "system/etc/build.prop";
    b.write_text_file("rom".into(), rel.into(), payload.clone())
        .unwrap();
    let req=json!({"partitions":["system"],"targetFs":"erofs","erofsCompression":"lz4","removeSourceDir":true}).to_string();
    let canceled = b.pack_partitions(
        "pack".into(),
        "rom".into(),
        req.clone(),
        Arc::new(CancelOnLog(b.clone())),
    );
    assert!(
        matches!(canceled, Err(FfiError::Canceled { .. })),
        "{canceled:?}"
    );
    assert!(!b.cancel_task("pack".into()));
    assert!(dir.path().join("work/rom/system").is_dir());
    let packed = b
        .pack_partitions("pack".into(), "rom".into(), req, events.clone())
        .unwrap();
    assert_eq!(packed.len(), 1);
    assert!(!dir.path().join("work/rom/system").exists());
    assert_eq!(
        parse(b.inspect_file_json(packed[0].clone(), true))["format"],
        "erofs"
    );
    assert_eq!(
        parse(b.list_output_files_json("rom".into()))[0]["absPath"],
        packed[0]
    );
    assert_eq!(
        parse(b.list_partitions_json("rom".into()))[0]["name"],
        "system"
    );
    assert_eq!(
        parse(b.inspect_partition_details_json("rom".into(), "system.img".into()))["format"],
        "erofs"
    );
    let unpacked = b
        .unpack_partitions(
            "unpack".into(),
            "rom".into(),
            r#"{"partitions":["out/system.img"]}"#.into(),
            events.clone(),
        )
        .unwrap();
    assert!(!unpacked.is_empty());
    assert_eq!(
        b.read_text_file("rom".into(), "unpacked/system/etc/build.prop".into(), 20000)
            .unwrap(),
        payload
    );
    let progress = events.progress.lock().clone();
    assert!(progress
        .iter()
        .all(|(_, cur, total, _)| *total == 100 && cur <= total));
    for stage in ["pack", "unpack"] {
        assert!(progress
            .iter()
            .any(|(s, n, _, msg)| s == stage && *n == 100 && !msg.is_empty()));
        assert!(!b.cancel_task(stage.into()));
    }
    assert!(events
        .logs
        .lock()
        .iter()
        .any(|(level, msg)| level == "info" && !msg.is_empty()));
    let zip = b
        .pack_rom_zip("zip".into(), "rom".into(), "{}".into(), events.clone())
        .unwrap();
    assert!(Path::new(&zip).is_file());
    assert!(Path::new(&zip).starts_with(dir.path().join("work/rom/dist")));
    let outputs = parse(b.list_output_files_json("rom".into()));
    let outputs_arr = outputs.as_array().unwrap();
    assert_eq!(outputs_arr[0]["category"], "dist");
    assert!(outputs_arr
        .iter()
        .any(|e| e["category"] == "output" && e["absPath"] == packed[0]));
    // Source / stock images must not leak into export center in Layered mode
    fs::write(dir.path().join("work/rom/source/payload.bin"), b"CrAU").unwrap();
    fs::write(dir.path().join("work/rom/images/boot.img"), b"boot").unwrap();
    let outputs_after = parse(b.list_output_files_json("rom".into()));
    assert!(outputs_after
        .as_array()
        .unwrap()
        .iter()
        .all(|e| !e["relPath"].as_str().unwrap().starts_with("source/")
            && !e["relPath"].as_str().unwrap().starts_with("images/")));
    b.delete_partition("rom".into(), "system".into()).unwrap();
    assert!(!Path::new(&packed[0]).exists());
}

#[test]
fn apk_backup_restore_and_bad_request_cleanup() {
    let (dir, b) = project();
    let events = Arc::new(Events::default());
    let rel = "system/app/Test/base.apk";
    b.write_text_file("rom".into(), rel.into(), "sample".into())
        .unwrap();
    let removed = parse(b.remove_apks_json("rom".into(), vec![rel.into()], true));
    assert_eq!(removed, json!({"removed":1,"backupCount":1}));
    assert_eq!(
        parse(b.scan_apks_json("scan".into(), "rom".into(), events.clone())),
        json!({"items":[],"backupCount":1})
    );
    assert_eq!(
        parse(b.restore_apks_json("rom".into(), None)),
        json!({"restored":1,"backupCount":0})
    );
    assert!(dir.path().join("work/rom").join(rel).is_file());
    assert!(b
        .remove_apks_json("rom".into(), vec!["../x.apk".into()], true)
        .is_err());
    assert!(matches!(
        b.import_source("bad".into(), "rom".into(), "{".into(), events.clone()),
        Err(FfiError::InvalidInput { .. })
    ));
    assert!(!b.cancel_task("bad".into()));
    assert!(matches!(
        b.scan_apks_json("".into(), "rom".into(), events),
        Err(FfiError::InvalidInput { .. })
    ));
}

#[test]
fn utilities_and_sparse_round_trip() {
    let (dir, b) = project();
    let events = Arc::new(Events::default());
    assert_eq!(
        parse(b.byte_calc_json("1.5".into(), "MiB".into()))["bytes"],
        1572864
    );
    assert!(b.byte_calc_json("1".into(), "???".into()).is_err());
    let raw = dir.path().join("test.img");
    let sparse = dir.path().join("test.sparse");
    let merged = dir.path().join("merged.img");
    let mut content = vec![0; 16384];
    content[..5000].fill(0xab);
    fs::write(&raw, &content).unwrap();
    ck_storage::img2simg(&raw, &sparse, 4096, 16384, &ck_common::NoopSink::new()).unwrap();
    let result = parse(b.merge_sparse(
        "merge".into(),
        vec![path(&sparse)],
        path(&merged),
        events.clone(),
    ));
    assert_eq!(result["mergedBytes"], 16384);
    assert_eq!(fs::read(&merged).unwrap(), content);
    let trim = parse(b.trim_raw_image("trim".into(), path(&merged), None, 4096, events));
    assert_eq!(trim["newBytes"], 8192);
    assert_eq!(fs::metadata(merged).unwrap().len(), 8192);
    let fstab = dir.path().join("fstab");
    let text = "system /system ext4 ro wait,avb=vbmeta\n";
    fs::write(&fstab, text).unwrap();
    assert_eq!(
        parse(b.edit_fstab_json(path(&fstab), "strip_avb".into(), true))["changedLines"],
        1
    );
    assert_eq!(fs::read_to_string(fstab).unwrap(), text);
    let vbmeta = dir.path().join("vbmeta.img");
    let mut header = [0; 256];
    header[..4].copy_from_slice(b"AVB0");
    fs::write(&vbmeta, header).unwrap();
    assert_eq!(parse(b.inspect_vbmeta_json(path(&vbmeta)))["flags"], 0);
    assert_eq!(
        parse(b.patch_vbmeta_flags_json(path(&vbmeta), 3))["flags"],
        3
    );
    let rules=parse(b.avc_to_rules_json("avc: denied { read } scontext=u:r:shell:s0 tcontext=u:object_r:system_file:s0 tclass=file".into()));
    assert_eq!(rules["ruleCount"], 1);
    assert!(
        parse(b.te_to_cil_json(rules["teRules"].as_str().unwrap().into()))["cilText"]
            .as_str()
            .unwrap()
            .contains("allow")
    );
}
