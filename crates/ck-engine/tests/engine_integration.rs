use ck_common::{
    detect_file_format, CancelToken, CkError, CkResult, ImageFormat, NoopSink, ProgressSink,
};
use ck_engine::{
    handle_mcp_request, parse_device_build_info, validate_project_name, ConvertRequest,
    ImportRequest, JobStatus, KitchenEngine, KitchenEvent, KitchenSettings, PackRequest,
    PackSuperRequest, PackZipRequest, PatchMetadataRequest, ProjectStructure, UnpackRequest,
};
use serde_json::json;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tempfile::tempdir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[test]
fn project_crud_and_build_prop_summary() {
    let tmp = tempdir().unwrap();
    let cfg_path = tmp.path().join("settings.json");
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Split;
    let engine = KitchenEngine::new(settings, Some(cfg_path.clone()));

    // Validate path traversal & Windows reserved names rejected
    assert!(validate_project_name("../escape").is_err());
    assert!(validate_project_name("a/b").is_err());
    assert!(validate_project_name("a\\b").is_err());
    assert!(validate_project_name("CON").is_err());
    assert!(validate_project_name("nul.txt").is_err());
    assert!(validate_project_name("COM1").is_err());
    assert!(validate_project_name(".").is_err());
    assert!(validate_project_name("..").is_err());
    assert!(validate_project_name(".hidden").is_err());
    assert!(validate_project_name("my_rom_v1").is_ok());

    // Create project
    let created = engine.create_project("songyuan_os4").unwrap();
    assert_eq!(created.name, "songyuan_os4");
    assert_eq!(
        engine.settings().active_project.as_deref(),
        Some("songyuan_os4")
    );
    assert!(cfg_path.is_file());

    // List projects
    let projects = engine.list_projects().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name, "songyuan_os4");

    // Populate synthetic build.prop files across priority hierarchy
    let work_dir = tmp.path().join("work").join("songyuan_os4");
    fs::create_dir_all(work_dir.join("system/system")).unwrap();
    fs::create_dir_all(work_dir.join("product/etc")).unwrap();
    fs::create_dir_all(work_dir.join("vendor")).unwrap();

    fs::write(
        work_dir.join("system/system/build.prop"),
        "\
# System build.prop
ro.build.version.release=16
ro.build.version.sdk=36
ro.build.version.security_patch=2026-12-01
ro.system.build.fingerprint=Xiaomi/songyuan/songyuan:16/BP2A/OS4.0.1:user/release-keys
ro.product.system.brand=Xiaomi
ro.product.system.manufacturer=Xiaomi
ro.system.build.date=Sat Dec 19 10:00:00 CST 2026
ro.product.cpu.abi=arm64-v8a
",
    )
    .unwrap();

    fs::write(
        work_dir.join("product/etc/build.prop"),
        "\
ro.product.product.brand=ProductBrand
ro.product.model=25108PN68C
ro.product.marketname=Xiaomi 17 Pro
ro.product.device=songyuan
ro.mi.os.version.name=OS4.0.1.0.WOBCNXM
ro.build.version.incremental=OS4.0.1.0.WOBCNXM
",
    )
    .unwrap();

    fs::write(
        work_dir.join("vendor/build.prop"),
        "\
ro.product.vendor.brand=Xiaomi
ro.build.version.release=15
",
    )
    .unwrap();

    // Summary parses device build info with priority merge
    let summary = engine.project_summary("songyuan_os4").unwrap();
    assert_eq!(summary.project, "songyuan_os4");
    assert!(summary.total_bytes > 0);
    assert!(summary.file_count >= 3);
    assert_eq!(summary.device.brand.as_deref(), Some("Xiaomi"));
    assert_eq!(summary.device.manufacturer.as_deref(), Some("Xiaomi"));
    assert_eq!(summary.device.model.as_deref(), Some("25108PN68C"));
    assert_eq!(summary.device.market_name.as_deref(), Some("Xiaomi 17 Pro"));
    assert_eq!(summary.device.device.as_deref(), Some("songyuan"));
    // system/system/build.prop (16) beats vendor/build.prop (15)
    assert_eq!(summary.device.android_version.as_deref(), Some("16"));
    assert_eq!(summary.device.sdk_version.as_deref(), Some("36"));
    assert_eq!(
        summary.device.os_version.as_deref(),
        Some("OS4.0.1.0.WOBCNXM")
    );
    assert_eq!(
        summary.device.incremental.as_deref(),
        Some("OS4.0.1.0.WOBCNXM")
    );
    assert_eq!(summary.device.security_patch.as_deref(), Some("2026-12-01"));
    assert_eq!(summary.device.abi.as_deref(), Some("arm64-v8a"));
    assert!(summary.device.fingerprint.is_some());

    // Rename project (active project updates too)
    let renamed = engine
        .rename_project("songyuan_os4", "songyuan_v2")
        .unwrap();
    assert_eq!(renamed.name, "songyuan_v2");
    assert_eq!(
        engine.settings().active_project.as_deref(),
        Some("songyuan_v2")
    );
    assert_eq!(engine.list_projects().unwrap().len(), 1);

    // Delete project (clears active project)
    engine.delete_project("songyuan_v2").unwrap();
    assert!(engine.list_projects().unwrap().is_empty());
    assert_eq!(engine.settings().active_project, None);
}

#[test]
fn pure_rust_erofs_pack_inspect_unpack_and_format_conversions() {
    let tmp = tempdir().unwrap();
    // Point external tools dir to an empty dir so built-in pure-Rust EROFS is exercised cleanly
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Single;
    settings.external_tools_dir = tmp.path().join("no_ext_tools").display().to_string();
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();

    engine.create_project("erofs_lab").unwrap();
    let work_dir = tmp.path().join("work").join("erofs_lab");
    let part_dir = work_dir.join("product");
    fs::create_dir_all(part_dir.join("etc")).unwrap();
    fs::create_dir_all(part_dir.join("bin")).unwrap();

    let prop_text = "ro.product.model=CervineTest\nro.build.version.release=16\n";
    let bin_payload = b"#!/system/bin/sh\necho hello cervine\n".repeat(256);
    fs::write(part_dir.join("etc/build.prop"), prop_text).unwrap();
    fs::write(part_dir.join("bin/cervine_tool"), &bin_payload).unwrap();

    // 1. Patch metadata explicitly
    let patch_reports = engine
        .patch_metadata_sync(
            "erofs_lab",
            &PatchMetadataRequest {
                partitions: vec!["product".into()],
                patch_fs_config: true,
                patch_file_contexts: true,
            },
            &sink,
        )
        .unwrap();
    assert_eq!(patch_reports.len(), 1);
    assert!(work_dir.join("config/product_fs_config").is_file());
    assert!(work_dir.join("config/product_file_contexts").is_file());

    // 2. Pack EROFS (pure-Rust built-in with lz4)
    let packed = engine
        .pack_partitions_sync(
            "erofs_lab",
            &PackRequest {
                partitions: vec!["product".into()],
                output_format: "raw".into(),
                target_fs: Some("erofs".into()),
                erofs_compression: "lz4".into(),
                utc_timestamp: Some(1_700_000_000),
                patch_fs_config: true,
                patch_file_contexts: true,
                remove_source_dir: true,
                ..PackRequest::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(packed.len(), 1);
    let erofs_img = packed[0].clone();
    assert!(erofs_img.is_file());
    assert!(!part_dir.exists());
    assert_eq!(detect_file_format(&erofs_img).unwrap(), ImageFormat::Erofs);
    let original_raw_bytes = fs::read(&erofs_img).unwrap();

    // 3. Inspect file full (with SHA-256) & partition details
    let inspected = engine.inspect_file(&erofs_img, true).unwrap();
    assert_eq!(inspected.format, "erofs");
    assert_eq!(inspected.sha256.as_ref().map(String::len), Some(64));
    assert!(inspected
        .details
        .iter()
        .any(|r| r.key.contains("Volume Name") && r.value == "product"));

    let part_details = engine
        .inspect_partition_details("erofs_lab", "product.img")
        .unwrap();
    assert_eq!(part_details.format, "erofs");
    assert!(part_details.sections.len() >= 2);

    // 4. Unpack EROFS back into directory and verify file contents
    let unpacked = engine
        .unpack_partitions_sync(
            "erofs_lab",
            &UnpackRequest {
                partitions: vec!["product.img".into()],
                source_kind: Some("auto".into()),
                delete_source: false,
            },
            &sink,
        )
        .unwrap();
    assert_eq!(unpacked.len(), 1);
    assert_eq!(
        fs::read_to_string(part_dir.join("etc/build.prop")).unwrap(),
        prop_text
    );
    assert_eq!(
        fs::read(part_dir.join("bin/cervine_tool")).unwrap(),
        bin_payload
    );
    assert!(work_dir.join("config/parts_info.json").is_file());

    // 5. Convert raw -> sparse -> new.dat.br -> raw!
    let sparse_outs = engine
        .convert_images_sync(
            "erofs_lab",
            &ConvertRequest {
                files: vec!["product.img".into()],
                src_format: "auto".into(),
                dst_format: "sparse".into(),
                ..ConvertRequest::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(
        detect_file_format(&sparse_outs[0]).unwrap(),
        ImageFormat::Sparse
    );

    let br_outs = engine
        .convert_images_sync(
            "erofs_lab",
            &ConvertRequest {
                files: vec!["product.img".into()],
                src_format: "auto".into(),
                dst_format: "br".into(),
                brotli_quality: 2,
                dat_version: 4,
                delete_source: true,
                ..ConvertRequest::default()
            },
            &sink,
        )
        .unwrap();
    assert!(br_outs[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ends_with(".new.dat.br"));
    assert!(work_dir.join("product.transfer.list").is_file());
    assert!(!work_dir.join("product.img").exists());

    let restored_raw = engine
        .convert_images_sync(
            "erofs_lab",
            &ConvertRequest {
                files: vec!["product.new.dat.br".into()],
                src_format: "auto".into(),
                dst_format: "raw".into(),
                delete_source: true,
                ..ConvertRequest::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(
        detect_file_format(&restored_raw[0]).unwrap(),
        ImageFormat::Erofs
    );
    assert_eq!(fs::read(&restored_raw[0]).unwrap(), original_raw_bytes);
}

#[test]
fn pure_rust_super_pack_and_unpack_roundtrip() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Single;
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();

    engine.create_project("super_lab").unwrap();
    let work_dir = tmp.path().join("work").join("super_lab");

    // Create two synthetic 4KiB-aligned partition images
    let sys_data: Vec<u8> = (0..(128 * 1024)).map(|i| (i % 251) as u8).collect();
    let ven_data: Vec<u8> = (0..(64 * 1024)).map(|i| ((i * 7) % 251) as u8).collect();
    fs::write(work_dir.join("system.img"), &sys_data).unwrap();
    fs::write(work_dir.join("vendor.img"), &ven_data).unwrap();

    // Pack sparse Virtual-A/B super.img with intentionally small requested size (tests auto-bump!)
    let info = engine
        .pack_super_sync(
            "super_lab",
            &PackSuperRequest {
                partitions: vec!["system".into(), "vendor".into()],
                group_name: "qti_dynamic_partitions".into(),
                block_device_name: "super".into(),
                super_size_bytes: 4096, // too small -> auto-adjusted to safe aligned minimum
                slot_mode: "virtual_ab".into(),
                sparse: true,
                readonly: true,
                delete_source: true,
            },
            &sink,
        )
        .unwrap();

    assert!(info.sparse);
    assert!(work_dir.join("super.img").is_file());
    assert!(!work_dir.join("system.img").exists());
    assert!(!work_dir.join("vendor.img").exists());

    // Inspect sparse super.img detects super sections
    let details = engine
        .inspect_partition_details("super_lab", "super.img")
        .unwrap();
    assert_eq!(details.format, "super");
    assert!(details
        .sections
        .iter()
        .any(|s| s.title.contains("Super (liblp)")));

    // Unpack super.img back into work dir (directly from sparse!)
    let unpacked = engine
        .unpack_partitions_sync(
            "super_lab",
            &UnpackRequest {
                partitions: vec!["system_a".into(), "vendor_a".into()],
                source_kind: Some("super".into()),
                delete_source: false,
            },
            &sink,
        )
        .unwrap();
    assert_eq!(unpacked.len(), 2);
    assert_eq!(fs::read(work_dir.join("system_a.img")).unwrap(), sys_data);
    assert_eq!(fs::read(work_dir.join("vendor_a.img")).unwrap(), ven_data);
}

#[test]
fn hybrid_rom_zip_import_and_apk_backup_restore() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Split;
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();

    engine.create_project("zip_lab").unwrap();
    let work_dir = tmp.path().join("work").join("zip_lab");
    let out_dir = work_dir.join("output");
    fs::create_dir_all(&out_dir).unwrap();

    // Write a 2 MiB image + a small image into output_dir, threshold 1 MiB
    fs::write(out_dir.join("boot.img"), vec![0xAA; 16 * 1024]).unwrap();
    fs::write(out_dir.join("system.img"), vec![0x55; 2 * 1024 * 1024]).unwrap();

    let zip_path = engine
        .pack_rom_zip_sync(
            "zip_lab",
            &PackZipRequest {
                output_path: None,
                hybrid_mode: true,
                device_code: Some("songyuan".into()),
                zstd_threshold_mb: Some(1),
                images: Vec::new(),
            },
            &sink,
        )
        .unwrap();
    assert!(zip_path.is_file());

    // Inspect generated hybrid ZIP contents
    {
        let mut archive = ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        assert!(archive.by_name("images/boot.img").is_ok());
        assert!(archive.by_name("images/system.img.zst").is_ok());
        let mut script = String::new();
        archive
            .by_name("META-INF/com/google/android/update-binary")
            .unwrap()
            .read_to_string(&mut script)
            .unwrap();
        assert!(script.contains("songyuan"));
        assert!(script.contains("zstd -dc"));
        assert!(script.contains(r#"[ -f "$STATUS/unzip" ]"#));
        assert!(script.contains(r#"[ -f "$STATUS/zstd" ]"#));
        assert!(script.contains("stream wc -c"));
        for name in ["flash_all.sh", "flash_all.bat"] {
            let mut code = String::new();
            archive
                .by_name(name)
                .unwrap()
                .read_to_string(&mut code)
                .unwrap();
            assert!(code.contains("fastboot flash boot"));
            assert!(code.contains("fastboot flash system"));
            assert!(code.contains("zstd -dc \"images/system.img.zst\""));
        }
    }

    // Test nested ZIP import
    let inner_zip = tmp.path().join("inner.zip");
    {
        let mut zw = ZipWriter::new(File::create(&inner_zip).unwrap());
        zw.start_file(
            "boot.img",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zw.write_all(b"ANDROID!dummy_boot").unwrap();
        zw.finish().unwrap();
    }
    let outer_zip = tmp.path().join("outer.zip");
    {
        let mut zw = ZipWriter::new(File::create(&outer_zip).unwrap());
        zw.start_file(
            "inner.zip",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zw.write_all(&fs::read(&inner_zip).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    engine.create_project("import_lab").unwrap();
    let imported = engine
        .import_source_sync(
            "import_lab",
            &ImportRequest {
                source_path: outer_zip.display().to_string(),
                source_name: None,
                auto_unpack: Some(false),
                keep_source_archive: None,
            },
            &sink,
        )
        .unwrap();
    assert_eq!(imported.len(), 1);
    assert!(tmp.path().join("work/import_lab/boot.img").is_file());

    // Test APK backup / remove / restore preserving relative path
    let apk_rel = "product/priv-app/DemoApp/DemoApp.apk";
    let apk_abs = work_dir.join(apk_rel);
    fs::create_dir_all(apk_abs.parent().unwrap()).unwrap();
    fs::write(&apk_abs, b"PK\x03\x04fakeapk").unwrap();

    let (removed, bcnt) = engine
        .remove_apks("zip_lab", &[apk_rel.to_string()], true)
        .unwrap();
    assert_eq!(removed, 1);
    assert_eq!(bcnt, 1);
    assert!(!apk_abs.exists());
    assert!(work_dir.join(".apk-backup").join(apk_rel).is_file());

    let (restored, bcnt_after) = engine.restore_apks("zip_lab", None).unwrap();
    assert_eq!(restored, 1);
    assert_eq!(bcnt_after, 0);
    assert!(apk_abs.is_file());
}

#[tokio::test]
async fn async_job_manager_broadcast_and_mcp_jsonrpc() {
    let tmp = tempdir().unwrap();
    let engine = KitchenEngine::with_work_root(tmp.path().join("work"));
    engine.create_project("mcp_proj").unwrap();

    // Subscribe before spawning job
    let mut rx = engine.jobs().subscribe();
    let job_id = engine
        .jobs()
        .spawn_blocking_job("Test Job", Some("mcp_proj".into()), |sink| {
            sink.info("Step 1 running");
            sink.step_progress(Some(50.0), "Halfway", 1, 2);
            sink.check_canceled()?;
            Ok(())
        });

    let mut saw_started = false;
    let mut saw_progress = false;
    let mut saw_log = false;
    let mut saw_finished = false;
    let mut saw_ws = false;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !(saw_started && saw_progress && saw_log && saw_finished && saw_ws) {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out waiting for job events")
            .expect("broadcast receive error");
        match ev {
            KitchenEvent::JobStarted { job_id: jid, .. } if jid == job_id => saw_started = true,
            KitchenEvent::JobProgress {
                job_id: jid,
                step,
                total_steps,
                ..
            } if jid == job_id => {
                if step == Some(1) && total_steps == Some(2) {
                    saw_progress = true;
                }
            }
            KitchenEvent::JobLog {
                job_id: Some(jid),
                message,
                ..
            } if jid == job_id && message.contains("Step 1") => saw_log = true,
            KitchenEvent::JobFinished {
                job_id: jid,
                status,
                ..
            } if jid == job_id => {
                assert_eq!(status, JobStatus::Completed);
                saw_finished = true;
            }
            KitchenEvent::WorkspaceChanged {
                project: Some(ref p),
            } if p == "mcp_proj" => saw_ws = true,
            _ => {}
        }
    }

    let job_info = engine.jobs().get_job(&job_id).unwrap();
    assert_eq!(job_info.status, JobStatus::Completed);
    assert_eq!(job_info.percent, Some(100.0));

    // Test MCP JSON-RPC: initialize, tools/list, tools/call (list_projects & list_toolchains)
    let init_resp = handle_mcp_request(
        &engine,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
    );
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "cervine-kitchen");

    let list_tools_resp = handle_mcp_request(
        &engine,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    let tools = list_tools_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);
    assert!(tools.iter().any(|t| t["name"] == "list_projects"));
    assert!(tools.iter().any(|t| t["name"] == "inspect_file"));

    let call_projects = handle_mcp_request(
        &engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "list_projects", "arguments": {} }
        }),
    );
    assert_eq!(call_projects["result"]["isError"], false);
    let text = call_projects["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["projects"][0]["name"], "mcp_proj");

    let call_tools = handle_mcp_request(
        &engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "list_toolchains", "arguments": {} }
        }),
    );
    assert_eq!(call_tools["result"]["isError"], false);

    let call_summary = handle_mcp_request(
        &engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "get_project_summary", "arguments": { "project": "mcp_proj" } }
        }),
    );
    assert_eq!(call_summary["result"]["isError"], false);

    let call_parts = handle_mcp_request(
        &engine,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "list_partitions", "arguments": { "project": "mcp_proj" } }
        }),
    );
    assert_eq!(call_parts["result"]["isError"], false);

    let bad_method = handle_mcp_request(
        &engine,
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "no/such_method" }),
    );
    assert_eq!(bad_method["error"]["code"], -32601);

    // Test job cancellation lifecycle
    let mut rx2 = engine.jobs().subscribe();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let cancel_id = engine
        .jobs()
        .spawn_blocking_job("Cancellable Job", None, move |sink| {
            let _ = started_tx.send(());
            loop {
                sink.check_canceled()?;
                std::thread::sleep(Duration::from_millis(10));
            }
        });
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(engine.jobs().cancel_job(&cancel_id));

    let cancel_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let ev = tokio::time::timeout_at(cancel_deadline, rx2.recv())
            .await
            .expect("timed out waiting for cancel finish")
            .expect("broadcast error");
        if let KitchenEvent::JobFinished { job_id, status, .. } = ev {
            if job_id == cancel_id {
                assert_eq!(status, JobStatus::Canceled);
                break;
            }
        }
    }
    assert_eq!(
        engine.jobs().get_job(&cancel_id).unwrap().status,
        JobStatus::Canceled
    );
}

#[test]
fn zip_slip_rejected_and_delete_partition_cleans_sidecars() {
    let tmp = tempdir().unwrap();
    let engine = KitchenEngine::with_work_root(tmp.path().join("work"));
    let sink = NoopSink::new();
    engine.create_project("sec_lab").unwrap();

    // Craft a ZIP containing a path traversal entry
    let evil_zip = tmp.path().join("evil.zip");
    {
        let mut zw = ZipWriter::new(File::create(&evil_zip).unwrap());
        zw.start_file(
            "../escaped.txt",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zw.write_all(b"evil").unwrap();
        zw.finish().unwrap();
    }
    let res = engine.import_source_sync(
        "sec_lab",
        &ImportRequest {
            source_path: evil_zip.display().to_string(),
            source_name: None,
            auto_unpack: Some(false),
            keep_source_archive: None,
        },
        &sink,
    );
    assert!(res.is_err());
    assert!(!tmp.path().join("work/escaped.txt").exists());

    // Test delete_partition removes image + sidecar files + zstd convert
    let work_dir = tmp.path().join("work/sec_lab");
    let raw_bytes = vec![0x42u8; 8192];
    fs::write(work_dir.join("odm.img"), &raw_bytes).unwrap();
    fs::write(work_dir.join("config/odm_fs_config"), "odm 0 0 0755\n").unwrap();
    fs::write(
        work_dir.join("config/odm_file_contexts"),
        "/odm u:object_r:vendor_file:s0\n",
    )
    .unwrap();

    let zst_outs = engine
        .convert_images_sync(
            "sec_lab",
            &ConvertRequest {
                files: vec!["odm.img".into()],
                src_format: "raw".into(),
                dst_format: "zstd".into(),
                zstd_level: 3,
                delete_source: true,
                ..ConvertRequest::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(detect_file_format(&zst_outs[0]).unwrap(), ImageFormat::Zstd);

    let back_raw = engine
        .convert_images_sync(
            "sec_lab",
            &ConvertRequest {
                files: vec!["odm.img.zst".into()],
                src_format: "auto".into(),
                dst_format: "raw".into(),
                delete_source: true,
                ..ConvertRequest::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(fs::read(&back_raw[0]).unwrap(), raw_bytes);

    engine.delete_partition("sec_lab", "odm").unwrap();
    assert!(!work_dir.join("odm.img").exists());
    assert!(!work_dir.join("config/odm_fs_config").exists());
    assert!(!work_dir.join("config/odm_file_contexts").exists());
}

#[test]
fn scan_partitions_filters_ota_metadata_and_keeps_real_partitions() {
    let tmp = tempdir().unwrap();
    let engine = KitchenEngine::with_work_root(tmp.path().join("work"));
    engine.create_project("ota_scan_lab").unwrap();
    let work_dir = tmp.path().join("work/ota_scan_lab");

    // Non-partition OTA metadata & script/config files that must be ignored
    for ignored in [
        "apex_info.pb",
        "care_map.pb",
        "care_map",
        "apex_info",
        "otacert",
        "compatibility.zip",
        "payload_properties.txt",
        "build.prop",
        "manifest.json",
        "metadata.xml",
        "cert.pem",
        "key.x509",
        "rom.sig",
        "checksum.sha256",
        "checksum.md5",
        "unpack.log",
        "flash.cfg",
        "device.ini",
        "flash_all.sh",
        "flash_all.bat",
        "helper.py",
        "README.md",
        "system.transfer.list",
        "system.patch.dat",
    ] {
        fs::write(work_dir.join(ignored), b"metadata").unwrap();
    }
    fs::create_dir_all(work_dir.join("META-INF/com/android")).unwrap();
    fs::write(work_dir.join("META-INF/com/android/metadata"), b"ota").unwrap();

    // Real firmware/partition files & unpacked directory that must be kept
    fs::write(work_dir.join("payload.bin"), b"CrAU\x00\x00\x00\x00").unwrap();
    fs::write(work_dir.join("boot.img"), b"ANDROID!dummy").unwrap();
    fs::write(work_dir.join("system.new.dat.br"), b"brotli").unwrap();
    fs::write(work_dir.join("super.img"), b"superdata").unwrap();
    fs::write(work_dir.join("modem.bin"), b"modem").unwrap();
    fs::create_dir_all(work_dir.join("product")).unwrap();
    fs::write(work_dir.join("product/marker"), b"ok").unwrap();

    let parts = engine.scan_partitions("ota_scan_lab").unwrap();
    let file_names: Vec<&str> = parts.iter().map(|p| p.file_name.as_str()).collect();

    assert!(file_names.contains(&"payload.bin"));
    assert!(file_names.contains(&"boot.img"));
    assert!(file_names.contains(&"system.new.dat.br"));
    assert!(file_names.contains(&"super.img"));
    assert!(file_names.contains(&"modem.bin"));
    assert!(file_names.contains(&"product"));

    assert!(!file_names.contains(&"apex_info.pb"));
    assert!(!file_names.contains(&"care_map.pb"));
    assert!(!file_names.contains(&"payload_properties.txt"));
    assert!(!file_names.contains(&"otacert"));
    assert!(!file_names.contains(&"compatibility.zip"));
    assert!(!file_names.contains(&"META-INF"));
    assert_eq!(parts.len(), 6);
}

#[test]
fn parse_device_build_info_hyperos4_mtk_dash_real_world() {
    let tmp = tempdir().unwrap();
    let work_dir = tmp.path();

    fs::create_dir_all(work_dir.join("system/system")).unwrap();
    fs::create_dir_all(work_dir.join("vendor")).unwrap();
    fs::create_dir_all(work_dir.join("mi_ext/etc")).unwrap();
    fs::create_dir_all(work_dir.join("odm_dlkm/etc")).unwrap();
    fs::create_dir_all(work_dir.join("vendor_dlkm/etc")).unwrap();
    fs::create_dir_all(work_dir.join("system_dlkm/etc")).unwrap();

    // GSI system build.prop with missi placeholders
    fs::write(
        work_dir.join("system/system/build.prop"),
        "\
ro.product.system.brand=Xiaomi
ro.product.system.device=missi
ro.product.system.model=missi
ro.system.build.id=CP2A.260605.016
ro.system.build.version.release=17
ro.system.build.version.sdk=37
",
    )
    .unwrap();

    // MTK vendor build.prop: earlier generic alps/mgvi lines overridden by later real lines!
    fs::write(
        work_dir.join("vendor/build.prop"),
        "\
ro.product.vendor.brand=alps
ro.product.vendor.device=mgvi_64_64only_armv82
ro.product.vendor.model=hal_mgvi_model
ro.product.vendor.manufacturer=alps
# Device-specific overrides later in the same file
ro.product.vendor.brand=Redmi
ro.product.vendor.manufacturer=Xiaomi
ro.product.vendor.device=dash
ro.product.vendor.model=2602BRT18C
",
    )
    .unwrap();

    // HyperOS 4 mi_ext build.prop
    fs::write(
        work_dir.join("mi_ext/etc/build.prop"),
        "\
ro.mi.os.version.incremental=OS4.0.5.0.XPLCNXM
ro.mi.os.version.name=OS4.0
ro.product.mod_device=dash
",
    )
    .unwrap();

    // DLKM partitions with marketname
    fs::write(
        work_dir.join("odm_dlkm/etc/build.prop"),
        "\
ro.product.odm_dlkm.brand=Redmi
ro.product.odm_dlkm.device=dash
ro.product.odm_dlkm.model=2602BRT18C
ro.product.odm_dlkm.marketname=REDMI Turbo 5 Max
",
    )
    .unwrap();

    let info = parse_device_build_info(work_dir);
    assert_eq!(info.brand.as_deref(), Some("Redmi"));
    assert_eq!(info.manufacturer.as_deref(), Some("Xiaomi"));
    assert_eq!(info.device.as_deref(), Some("dash"));
    assert_eq!(info.model.as_deref(), Some("2602BRT18C"));
    assert_eq!(info.market_name.as_deref(), Some("REDMI Turbo 5 Max"));
    assert_eq!(info.os_version.as_deref(), Some("OS4.0.5.0.XPLCNXM"));
    assert_eq!(info.android_version.as_deref(), Some("17"));
    assert_eq!(info.sdk_version.as_deref(), Some("37"));
}

#[test]
fn pack_rom_zip_excludes_payload_metadata_and_deduplicates_sdat_in_hybrid_mode() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Single;
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();

    engine.create_project("clean_zip_lab").unwrap();
    let work_dir = tmp.path().join("work/clean_zip_lab");

    // Source OTA leftovers that must NEVER enter the packed ROM ZIP
    fs::write(work_dir.join("payload.bin"), b"CrAUsource_payload").unwrap();
    fs::write(work_dir.join("apex_info.pb"), b"pb").unwrap();
    fs::write(work_dir.join("care_map.pb"), b"pb").unwrap();
    fs::write(work_dir.join("build.prop"), b"ro.test=1\n").unwrap();
    fs::write(work_dir.join("summary.json"), b"{}").unwrap();
    fs::write(work_dir.join("unpack.log"), b"log").unwrap();
    fs::create_dir_all(work_dir.join("META-INF/com/android")).unwrap();
    fs::write(work_dir.join("META-INF/com/android/metadata"), b"old-meta").unwrap();
    fs::write(work_dir.join("META-INF/com/android/otacert"), b"old-cert").unwrap();

    // Partition `system` has BOTH system.img AND orphan sdat artifacts -> only system.img should be packed
    fs::write(work_dir.join("system.img"), vec![0x42u8; 2 * 1024 * 1024]).unwrap();
    fs::write(work_dir.join("system.new.dat.br"), b"dup_br").unwrap();
    fs::write(work_dir.join("system.new.dat"), b"dup_dat").unwrap();
    fs::write(work_dir.join("system.transfer.list"), b"dup_tl").unwrap();
    fs::write(work_dir.join("system.patch.dat"), b"dup_patch").unwrap();

    // Partition `vendor` ONLY has sdat artifacts (no vendor.img) -> must be included normally
    fs::write(work_dir.join("vendor.new.dat.br"), b"vendor_br").unwrap();
    fs::write(work_dir.join("vendor.transfer.list"), b"vendor_tl").unwrap();
    fs::write(work_dir.join("vendor.patch.dat"), b"vendor_patch").unwrap();

    let zip_path = engine
        .pack_rom_zip_sync(
            "clean_zip_lab",
            &PackZipRequest {
                output_path: None,
                hybrid_mode: true,
                device_code: Some("dash".into()),
                zstd_threshold_mb: Some(1),
                images: Vec::new(),
            },
            &sink,
        )
        .unwrap();

    let mut archive = ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index_raw(i).unwrap().name().to_string())
        .collect();

    // Hybrid-staged system.img.zst + generated update-binary/updater-script
    assert!(names.iter().any(|n| n == "images/system.img.zst"));
    assert!(names
        .iter()
        .any(|n| n == "META-INF/com/google/android/update-binary"));
    assert!(names
        .iter()
        .any(|n| n == "META-INF/com/google/android/updater-script"));

    // Orphan system sdat companions deduplicated
    assert!(!names.iter().any(|n| n.contains("system.new.dat")));
    assert!(!names.iter().any(|n| n.contains("system.transfer.list")));
    assert!(!names.iter().any(|n| n.contains("system.patch.dat")));

    // Standalone vendor sdat artifacts preserved
    assert!(names.iter().any(|n| n == "vendor.new.dat.br"));
    assert!(names.iter().any(|n| n == "vendor.transfer.list"));
    assert!(names.iter().any(|n| n == "vendor.patch.dat"));

    // Excluded leftovers absent
    assert!(!names.iter().any(|n| n.contains("payload.bin")));
    assert!(!names.iter().any(|n| n.ends_with(".pb")));
    assert!(!names.iter().any(|n| n.ends_with(".prop")));
    assert!(!names.iter().any(|n| n.ends_with(".json")));
    assert!(!names.iter().any(|n| n.ends_with(".log")));
    assert!(!names.iter().any(|n| n.contains("META-INF/com/android/")));
}

struct RecordingCancelSink {
    percents: Mutex<Vec<f32>>,
    cancel_after_checks: Option<usize>,
    checks: AtomicUsize,
    cancel: CancelToken,
}

impl RecordingCancelSink {
    fn new(cancel_after_checks: Option<usize>) -> Self {
        Self {
            percents: Mutex::new(Vec::new()),
            cancel_after_checks,
            checks: AtomicUsize::new(0),
            cancel: CancelToken::new(),
        }
    }
}

impl ProgressSink for RecordingCancelSink {
    fn progress(&self, percent: Option<f32>, _message: &str) {
        if let Some(p) = percent {
            self.percents.lock().unwrap().push(p);
        }
    }

    fn log(&self, _level: ck_common::LogLevel, _message: &str) {}

    fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    fn check_canceled(&self) -> CkResult<()> {
        let count = self.checks.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(limit) = self.cancel_after_checks {
            if count >= limit {
                self.cancel.cancel();
            }
        }
        if self.cancel.is_canceled() {
            Err(CkError::Canceled)
        } else {
            Ok(())
        }
    }
}

#[test]
fn extract_zip_safe_byte_weighted_progress_and_mid_copy_cancellation() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Single;
    let engine = KitchenEngine::new(settings, None);
    engine.create_project("stream_lab").unwrap();

    // Build a ZIP with a tiny entry + a 1.5 MiB entry (6 chunks of 256 KiB)
    let zip_src = tmp.path().join("big.zip");
    {
        let mut zw = ZipWriter::new(File::create(&zip_src).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file("tiny.bin", opts).unwrap();
        zw.write_all(b"abcd").unwrap();
        zw.start_file("big.img", opts).unwrap();
        zw.write_all(&vec![0xABu8; 1536 * 1024]).unwrap();
        zw.finish().unwrap();
    }

    // 1. Full extraction emits multiple smooth byte-weighted progress updates (not stuck on entry count!)
    let rec_sink = RecordingCancelSink::new(None);
    let imported = engine
        .import_source_sync(
            "stream_lab",
            &ImportRequest {
                source_path: zip_src.display().to_string(),
                source_name: None,
                auto_unpack: Some(false),
                keep_source_archive: None,
            },
            &rec_sink,
        )
        .unwrap();
    assert_eq!(imported.len(), 2);
    let pcts = rec_sink.percents.lock().unwrap().clone();
    // Must have intermediate byte-weighted updates between 5% and 95% during big.img extraction
    let intermediate_count = pcts.iter().filter(|&&p| p > 5.0 && p < 95.0).count();
    assert!(
        intermediate_count >= 3,
        "expected smooth mid-file progress updates, got {pcts:?}"
    );
    assert!((pcts.last().copied().unwrap_or_default() - 100.0).abs() < 0.01);

    // 2. Mid-copy cancellation aborts and cleans up the partial file
    engine.create_project("cancel_lab").unwrap();
    let cancel_work = tmp.path().join("work/cancel_lab");
    // Cancel during big.img after the first entry has been committed.
    let cancel_sink = RecordingCancelSink::new(Some(12));
    let err = engine
        .import_source_sync(
            "cancel_lab",
            &ImportRequest {
                source_path: zip_src.display().to_string(),
                source_name: None,
                auto_unpack: Some(false),
                keep_source_archive: None,
            },
            &cancel_sink,
        )
        .unwrap_err();
    assert!(
        matches!(err, CkError::Canceled),
        "expected Canceled, got {err:?}"
    );
    assert!(
        !cancel_work.join("big.img").exists(),
        "partial output file big.img must be cleaned up on cancel"
    );
    let big_img = cancel_work.join("big.img");
    fs::write(&big_img, b"previous").unwrap();
    for (src, limit) in [
        (&zip_src, 12),
        (&tmp.path().join("work/stream_lab/big.img"), 5),
    ] {
        let req = ImportRequest {
            source_path: src.display().to_string(),
            source_name: None,
            auto_unpack: Some(false),
            keep_source_archive: None,
        };
        let err = engine
            .import_source_sync("cancel_lab", &req, &RecordingCancelSink::new(Some(limit)))
            .unwrap_err();
        assert!(matches!(err, CkError::Canceled));
        assert_eq!(fs::read(&big_img).unwrap(), b"previous");
        assert!(fs::read_dir(&cancel_work).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".tmp")));
    }
}

fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn encode_partition_update(name: &str, size: u64) -> Vec<u8> {
    let mut part_info = Vec::new();
    part_info.push(0x08); // field 1: size
    encode_varint(size, &mut part_info);

    let mut msg = Vec::new();
    msg.push(0x0A); // field 1: partition_name
    encode_varint(name.len() as u64, &mut msg);
    msg.extend_from_slice(name.as_bytes());
    msg.push(0x3A); // field 7: new_partition_info
    encode_varint(part_info.len() as u64, &mut msg);
    msg.extend_from_slice(&part_info);
    msg
}

fn build_minimal_payload_bin(partitions: &[(&str, u64)]) -> Vec<u8> {
    let mut manifest = Vec::new();
    manifest.push(0x18); // field 3: block_size
    encode_varint(4096, &mut manifest);
    for &(name, size) in partitions {
        let pu = encode_partition_update(name, size);
        manifest.push(0x6A); // field 13: partitions
        encode_varint(pu.len() as u64, &mut manifest);
        manifest.extend_from_slice(&pu);
    }

    let mut payload = Vec::new();
    payload.extend_from_slice(b"CrAU");
    payload.extend_from_slice(&2u64.to_be_bytes());
    payload.extend_from_slice(&(manifest.len() as u64).to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(&manifest);
    payload
}

#[test]
fn inspect_file_full_ota_zip_and_non_ota_zip() {
    let tmp = tempdir().unwrap();
    let engine = KitchenEngine::with_work_root(tmp.path().join("work"));

    // 1. OTA ZIP with stored payload.bin
    let ota_zip = tmp.path().join("hyperos4_ota.zip");
    {
        let payload =
            build_minimal_payload_bin(&[("boot", 4096), ("system", 8192), ("vendor", 4096)]);
        let mut zw = ZipWriter::new(File::create(&ota_zip).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file("payload.bin", opts).unwrap();
        zw.write_all(&payload).unwrap();
        zw.finish().unwrap();
    }

    let inspected = engine.inspect_file(&ota_zip, false).unwrap();
    assert_eq!(inspected.format, "zip");
    assert!(inspected
        .details
        .iter()
        .any(|r| r.key == "OTA Payload: Version" && r.value == "2"));
    assert!(inspected
        .details
        .iter()
        .any(|r| r.key == "OTA Payload: Block Size" && r.value == "4096 B"));
    assert!(inspected.details.iter().any(|r| {
        r.key == "OTA Payload: Partitions"
            && r.value.contains('3')
            && r.value.contains("boot")
            && r.value.contains("system")
            && r.value.contains("vendor")
    }));

    // 2. Ordinary non-OTA ZIP gracefully succeeds without OTA Payload rows
    let plain_zip = tmp.path().join("plain.zip");
    {
        let mut zw = ZipWriter::new(File::create(&plain_zip).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file("hello.txt", opts).unwrap();
        zw.write_all(b"world").unwrap();
        zw.finish().unwrap();
    }

    let plain_inspected = engine.inspect_file(&plain_zip, false).unwrap();
    assert_eq!(plain_inspected.format, "zip");
    assert!(!plain_inspected
        .details
        .iter()
        .any(|r| r.key.starts_with("OTA Payload:")));
}

#[test]
fn fastboot_tgz_auto_flattens_wrapper_and_filters_scripts() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Single;
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();
    engine.create_project("fastboot_lab").unwrap();
    let work_dir = tmp.path().join("work/fastboot_lab");

    // Build synthetic Xiaomi Fastboot .tgz:
    //   device_images_1.0/images/boot.img
    //   device_images_1.0/images/super.img
    //   device_images_1.0/images/rawprogram0.xml
    //   device_images_1.0/flash_all.sh
    //   device_images_1.0/flash_guide.html
    let tgz_path = tmp.path().join("device_images_1.0.tgz");
    {
        let f = File::create(&tgz_path).unwrap();
        let enc = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
        let mut builder = tar::Builder::new(enc);

        let entries: &[(&str, &[u8])] = &[
            (
                "device_images_1.0/images/boot.img",
                b"ANDROID!fastboot_boot",
            ),
            ("device_images_1.0/images/super.img", b"super_image_bytes"),
            (
                "device_images_1.0/images/rawprogram0.xml",
                b"<data><program filename=\"super.img\" /></data>",
            ),
            (
                "device_images_1.0/flash_all.sh",
                b"#!/bin/sh\nfastboot flash boot boot.img\n",
            ),
            ("device_images_1.0/flash_guide.html", b"<html>flash</html>"),
        ];
        for &(rel, payload) in entries {
            let mut hdr = tar::Header::new_gnu();
            hdr.set_size(payload.len() as u64);
            hdr.set_mode(0o644);
            hdr.set_cksum();
            builder.append_data(&mut hdr, rel, payload).unwrap();
        }
        let enc = builder.into_inner().unwrap();
        enc.finish().unwrap();
    }

    let imported = engine
        .import_source_sync(
            "fastboot_lab",
            &ImportRequest {
                source_path: tgz_path.display().to_string(),
                source_name: None,
                auto_unpack: Some(false),
                keep_source_archive: None,
            },
            &sink,
        )
        .unwrap();
    assert!(!imported.is_empty());

    // Wrapper folder was removed and real partition images live directly in work_dir
    assert!(!work_dir.join("device_images_1.0").exists());
    assert!(work_dir.join("boot.img").is_file());
    assert!(work_dir.join("super.img").is_file());

    // scan_partitions exposes boot.img and super.img while hiding flash_all.sh, rawprogram0.xml, flash_guide.html
    let parts = engine.scan_partitions("fastboot_lab").unwrap();
    let names: Vec<&str> = parts.iter().map(|p| p.file_name.as_str()).collect();
    assert!(names.contains(&"boot.img"), "got {names:?}");
    assert!(names.contains(&"super.img"), "got {names:?}");
    assert!(!names.contains(&"flash_all.sh"));
    assert!(!names.contains(&"rawprogram0.xml"));
    assert!(!names.contains(&"flash_guide.html"));
    assert!(!names.contains(&"device_images_1.0"));
    assert_eq!(parts.len(), 2);
}

#[test]
fn parse_device_build_info_miui13_fallbacks() {
    let tmp = tempdir().unwrap();
    let work_dir = tmp.path();

    fs::create_dir_all(work_dir.join("system/system")).unwrap();
    fs::create_dir_all(work_dir.join("vendor")).unwrap();
    fs::create_dir_all(work_dir.join("odm/etc")).unwrap();

    fs::write(
        work_dir.join("system/system/build.prop"),
        "\
ro.miui.ui.version.name=V130
ro.build.version.release=12
ro.build.version.sdk=31
",
    )
    .unwrap();

    fs::write(
        work_dir.join("vendor/build.prop"),
        "\
ro.vendor.build.security_patch=2023-06-01
ro.product.vendor.brand=Xiaomi
ro.product.vendor.device=thor
",
    )
    .unwrap();

    fs::write(
        work_dir.join("odm/etc/build.prop"),
        "\
ro.odm.product.cpu.abilist=arm64-v8a,armeabi-v7a,armeabi
",
    )
    .unwrap();

    let info = parse_device_build_info(work_dir);
    assert_eq!(info.os_version.as_deref(), Some("MIUI 13"));
    assert_eq!(info.security_patch.as_deref(), Some("2023-06-01"));
    assert_eq!(info.abi.as_deref(), Some("arm64-v8a,armeabi-v7a,armeabi"));
    assert_eq!(info.brand.as_deref(), Some("Xiaomi"));
    assert_eq!(info.device.as_deref(), Some("thor"));

    // Verify MIUI 12.5 and MIUI 14 formatting as well
    fs::write(
        work_dir.join("system/system/build.prop"),
        "ro.miui.ui.version.name=V125\n",
    )
    .unwrap();
    assert_eq!(
        parse_device_build_info(work_dir).os_version.as_deref(),
        Some("MIUI 12.5")
    );

    fs::write(
        work_dir.join("system/system/build.prop"),
        "ro.miui.ui.version.name=V140\n",
    )
    .unwrap();
    assert_eq!(
        parse_device_build_info(work_dir).os_version.as_deref(),
        Some("MIUI 14")
    );
}

#[test]
fn host_junk_filtered_in_scan_partitions_and_pack_rom_zip() {
    let tmp = tempdir().unwrap();
    let engine = KitchenEngine::with_work_root(tmp.path().join("work"));
    let sink = NoopSink::new();
    engine.create_project("hygiene_lab").unwrap();
    let work_dir = tmp.path().join("work/hygiene_lab");

    fs::write(work_dir.join("boot.img"), b"ANDROID!fakeboot").unwrap();
    fs::write(work_dir.join(".DS_Store"), b"mac").unwrap();
    fs::write(work_dir.join("._boot.img"), b"appledouble").unwrap();
    fs::write(work_dir.join("Thumbs.db"), b"win").unwrap();
    fs::write(work_dir.join("desktop.ini"), b"[.ShellClassInfo]").unwrap();
    fs::create_dir_all(work_dir.join("__MACOSX")).unwrap();
    fs::write(work_dir.join("__MACOSX/._boot.img"), b"fork").unwrap();

    let parts = engine.scan_partitions("hygiene_lab").unwrap();
    let names: Vec<&str> = parts.iter().map(|p| p.file_name.as_str()).collect();
    assert_eq!(names, vec!["boot.img"]);

    let zip_out = engine
        .pack_rom_zip_sync(
            "hygiene_lab",
            &PackZipRequest {
                output_path: None,
                hybrid_mode: false,
                device_code: None,
                zstd_threshold_mb: None,
                images: Vec::new(),
            },
            &sink,
        )
        .unwrap();
    let mut zr = zip::ZipArchive::new(File::open(&zip_out).unwrap()).unwrap();
    let mut entry_names = Vec::new();
    for i in 0..zr.len() {
        entry_names.push(zr.by_index(i).unwrap().name().to_string());
    }
    assert!(
        entry_names.iter().any(|n| n == "boot.img"),
        "{entry_names:?}"
    );
    for junk in [
        ".DS_Store",
        "._boot.img",
        "__MACOSX",
        "Thumbs.db",
        "desktop.ini",
    ] {
        assert!(
            !entry_names.iter().any(|n| n.contains(junk)),
            "junk leaked into ROM ZIP: {junk} in {entry_names:?}"
        );
    }
}

#[test]
fn import_source_uses_source_name_hint_for_extensionless_fd_path() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.project_structure = ProjectStructure::Single;
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();
    engine.create_project("fd_lab").unwrap();
    let work_dir = tmp.path().join("work/fd_lab");

    // Simulate `/proc/self/fd/74`: extensionless file path whose display name is `.tgz`
    let fd_like_path = tmp.path().join("74");
    {
        let f = File::create(&fd_like_path).unwrap();
        let gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
        let mut builder = tar::Builder::new(gz);
        let payload = b"ANDROID!bootdata";
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(payload.len() as u64);
        hdr.set_mode(0o644);
        hdr.set_cksum();
        builder
            .append_data(&mut hdr, "songyuan_fb/images/boot.img", &payload[..])
            .unwrap();
        let gz = builder.into_inner().unwrap();
        gz.finish().unwrap();
    }

    let imported = engine
        .import_source_sync(
            "fd_lab",
            &ImportRequest {
                source_path: fd_like_path.display().to_string(),
                source_name: Some("Songyuan_Images.tgz".to_string()),
                auto_unpack: Some(false),
                keep_source_archive: None,
            },
            &sink,
        )
        .unwrap();
    assert!(!imported.is_empty());
    assert!(work_dir.join("boot.img").is_file());
    assert!(!work_dir.join("74").exists());
}

fn project_fixture(split: bool) -> (tempfile::TempDir, KitchenEngine, std::path::PathBuf) {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path());
    settings.project_structure = if split {
        ProjectStructure::Split
    } else {
        ProjectStructure::Single
    };
    let engine = KitchenEngine::new(settings, None);
    engine.create_project("lab").unwrap();
    let work = tmp.path().join("lab");
    (tmp, engine, work)
}

#[test]
fn exact_entries_are_location_aware_and_leave_sidecars_intact() {
    let (_tmp, engine, work) = project_fixture(true);
    let out = work.join("output");
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(work.join("system")).unwrap();
    fs::write(work.join("system/a"), b"dir").unwrap();
    fs::write(work.join("system.img"), b"input").unwrap();
    fs::write(out.join("system.img"), b"output").unwrap();
    let sidecar = work.join("config/system_fs_config");
    fs::write(&sidecar, b"keep").unwrap();
    assert_eq!(
        engine
            .inspect_partition_details("lab", "system.img")
            .unwrap()
            .size_bytes,
        5
    );
    assert_eq!(
        engine
            .inspect_partition_entry_details("lab", "system.img", Some(true))
            .unwrap()
            .size_bytes,
        6
    );
    assert!(engine
        .delete_partition_entry("lab", "../system.img", None)
        .is_err());
    assert!(engine
        .delete_partition_entry("lab", "config", None)
        .is_err());
    engine
        .delete_partition_entry("lab", "system.img", Some(true))
        .unwrap();
    assert!(!out.join("system.img").exists());
    assert!(engine
        .inspect_partition_entry_details("lab", "system.img", Some(true))
        .is_err());
    let hint = engine
        .inspect_file_full_with_name(&work.join("system.img"), Some("vendor.new.dat.br"), true)
        .unwrap();
    assert_eq!(
        (hint.file_name.as_str(), hint.format.as_str()),
        ("vendor.new.dat.br", "brotli")
    );
    assert_eq!(hint.sha256.unwrap().len(), 64);
    engine.delete_partition("lab", "system.img").unwrap();
    assert!(!work.join("system.img").exists());
    assert!(work.join("system/a").exists() && sidecar.exists());
    engine.delete_partition("lab", "system").unwrap();
    assert!(!work.join("system").exists() && !sidecar.exists());
}

#[test]
fn apk_backup_and_restore_conflicts_keep_both_versions() {
    let (_tmp, engine, work) = project_fixture(false);
    let rel = "system/app/example.apk";
    let apk = work.join(rel);
    fs::create_dir_all(apk.parent().unwrap()).unwrap();
    fs::write(&apk, b"old").unwrap();
    engine.remove_apks("lab", &[rel.into()], true).unwrap();
    fs::write(&apk, b"new").unwrap();
    assert!(engine
        .remove_apks("lab", &[rel.into()], true)
        .unwrap_err()
        .to_string()
        .contains("example.apk"));
    assert!(engine
        .restore_apks("lab", None)
        .unwrap_err()
        .to_string()
        .contains("example.apk"));
    assert_eq!(fs::read(&apk).unwrap(), b"new");
    assert_eq!(
        fs::read(work.join(".apk-backup").join(rel)).unwrap(),
        b"old"
    );
}

#[test]
fn strict_rpc_envelopes_notifications_and_tool_arguments() {
    let (_tmp, engine, _) = project_fixture(false);
    for body in [
        json!({"method":"ping"}),
        json!({"jsonrpc":"1.0","method":"ping","id":1}),
        json!({"jsonrpc":"2.0","id":false,"method":"ping"}),
        json!({}),
    ] {
        assert_eq!(
            engine.handle_request_optional(&body).unwrap()["error"]["code"],
            -32600
        );
    }
    for method in ["ping", "notifications/initialized", "unknown", "tools/call"] {
        assert!(engine
            .handle_request_optional(&json!({"jsonrpc":"2.0","method":method}))
            .is_none());
    }
    assert!(engine
        .handle_request_optional(&json!({"jsonrpc":"2.0","method":"ping","id":null}))
        .is_some());
    for args in [json!([]), json!(false), json!("string"), json!(1)] {
        let result = engine.handle_mcp(&json!({"jsonrpc":"2.0","method":"tools/call","id":1,"params":{"name":"list_projects","arguments":args}}));
        assert_eq!(result["error"]["code"], -32602);
    }
    let result = engine.handle_mcp(
        &json!({"jsonrpc":"2.0","method":"tools/call","id":1,"params":{"name":"missing"}}),
    );
    assert_eq!(result["error"]["code"], -32602);
    let result = engine.handle_mcp(&json!({"jsonrpc":"2.0","method":"tools/call","id":1,"params":{"name":"list_projects","arguments":null}}));
    assert_eq!(result["result"]["isError"], false);
}

#[test]
fn sdat_conversion_preserves_new_companions_and_decodes_outer_layers() {
    let (_tmp, engine, work) = project_fixture(false);
    let sink = NoopSink::new();
    let mut data = vec![0u8; 12288];
    data[4096..8192].fill(0x69);
    let raw = work.join("vendor.img");
    fs::write(&raw, &data).unwrap();
    let convert = |src: &str, dst: &str| {
        engine
            .convert_images_sync(
                "lab",
                &ConvertRequest {
                    files: vec![src.into()],
                    dst_format: dst.into(),
                    delete_source: true,
                    ..Default::default()
                },
                &sink,
            )
            .unwrap();
    };
    for (src, dst) in [
        ("vendor.img", "dat"),
        ("vendor.new.dat", "br"),
        ("vendor.new.dat.br", "dat"),
    ] {
        convert(src, dst);
        assert!(!work.join(src).exists());
        assert!(work.join("vendor.transfer.list").is_file());
        assert!(work.join("vendor.patch.dat").is_file());
    }
    for (suffix, algo) in [
        ("zst", ck_common::CompressionAlgo::Zstd),
        ("xz", ck_common::CompressionAlgo::Xz),
    ] {
        let name = format!("vendor.new.dat.{suffix}");
        let packed = work.join(&name);
        ck_common::compress_file(algo, &work.join("vendor.new.dat"), &packed, 3, &sink).unwrap();
        engine
            .unpack_partitions_sync(
                "lab",
                &UnpackRequest {
                    partitions: vec![name.clone()],
                    ..Default::default()
                },
                &sink,
            )
            .unwrap();
        assert_eq!(fs::read(&raw).unwrap(), data);
        fs::remove_file(&raw).unwrap();
        engine
            .convert_images_sync(
                "lab",
                &ConvertRequest {
                    files: vec![name],
                    ..Default::default()
                },
                &sink,
            )
            .unwrap();
        assert_eq!(fs::read(&raw).unwrap(), data);
    }
}

#[test]
fn split_inputs_and_container_selection_preserve_sources_on_no_match() {
    let (_tmp, engine, work) = project_fixture(true);
    let out = work.join("output");
    fs::create_dir_all(&out).unwrap();
    let sink = NoopSink::new();
    let data = vec![0x62; 8192];
    fs::write(work.join("system.img"), &data).unwrap();
    fs::write(out.join("system.img"), vec![0x78; 4096]).unwrap();
    engine
        .pack_super_sync(
            "lab",
            &PackSuperRequest {
                partitions: vec!["work/system.img".into()],
                slot_mode: "a_only".into(),
                ..Default::default()
            },
            &sink,
        )
        .unwrap();
    fs::write(work.join("super.img"), b"wrong location").unwrap();
    let unpack = |spec: &str, delete_source| {
        engine.unpack_partitions_sync(
            "lab",
            &UnpackRequest {
                partitions: vec![spec.into()],
                source_kind: Some("super".into()),
                delete_source,
            },
            &sink,
        )
    };
    assert!(matches!(
        unpack("out/missing", true),
        Err(CkError::NotFound(_))
    ));
    assert!(out.join("super.img").is_file());
    assert_eq!(unpack("out/super.img", true).unwrap().len(), 1);
    assert_eq!(fs::read(work.join("system.img")).unwrap(), data);
    assert!(!out.join("super.img").exists());
    engine
        .convert_images_sync(
            "lab",
            &ConvertRequest {
                files: vec!["work/system.img".into()],
                dst_format: "sparse".into(),
                ..Default::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(
        detect_file_format(&out.join("system.img")).unwrap(),
        ImageFormat::Sparse
    );
    fs::write(work.join("system.img"), b"wrong location").unwrap();
    engine
        .unpack_partitions_sync(
            "lab",
            &UnpackRequest {
                partitions: vec!["out/system.img".into()],
                delete_source: true,
                ..Default::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(fs::read(work.join("system.img")).unwrap(), data);
    assert!(!out.join("system.img").exists());
    assert!(engine
        .convert_images_sync(
            "lab",
            &ConvertRequest {
                files: vec!["out/../system.img".into()],
                ..Default::default()
            },
            &sink
        )
        .is_err());
}

#[test]
fn update_app_and_payload_container_names_are_not_inner_filters() {
    let (_tmp, engine, work) = project_fixture(false);
    let mut app = vec![0u8; 98];
    app[..4].copy_from_slice(&[0x55, 0xaa, 0x5a, 0xa5]);
    app[4..8].copy_from_slice(&98u32.to_le_bytes());
    app[24..28].copy_from_slice(&4u32.to_le_bytes());
    app[60..64].copy_from_slice(b"BOOT");
    app.extend_from_slice(b"data");
    for (kind, file, bytes) in [
        ("update_app", "UPDATE.APP", app),
        (
            "payload",
            "payload.bin",
            build_minimal_payload_bin(&[("system", 4096)]),
        ),
    ] {
        let path = work.join(file);
        fs::write(&path, &bytes).unwrap();
        let run = |spec: &str| {
            engine.unpack_partitions_sync(
                "lab",
                &UnpackRequest {
                    source_kind: Some(kind.into()),
                    partitions: vec![spec.into()],
                    delete_source: true,
                },
                &NoopSink::new(),
            )
        };
        assert!(matches!(run("missing"), Err(CkError::NotFound(_))));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(run(file).unwrap().len(), 1);
        assert!(!path.exists());
    }
}

fn zip_bytes(zip: &mut ZipArchive<File>, name: &str) -> Vec<u8> {
    let mut data = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut data).unwrap();
    data
}

#[test]
fn sparse_hybrid_uses_raw_bytes_and_unwrap_never_deletes_its_result() {
    let (_tmp, engine, work) = project_fixture(false);
    let sink = NoopSink::new();
    let bytes = [0x6b; 8192];
    let image = work.join("odm.img");
    fs::write(&image, bytes).unwrap();
    engine
        .convert_images_sync(
            "lab",
            &ConvertRequest {
                files: vec!["odm.img".into()],
                dst_format: "sparse".into(),
                ..Default::default()
            },
            &sink,
        )
        .unwrap();
    for threshold in [0, 1] {
        let zip = engine
            .pack_rom_zip_sync(
                "lab",
                &PackZipRequest {
                    hybrid_mode: true,
                    zstd_threshold_mb: Some(threshold),
                    ..Default::default()
                },
                &sink,
            )
            .unwrap();
        let mut zip = ZipArchive::new(File::open(zip).unwrap()).unwrap();
        let raw = if threshold == 0 {
            zstd::decode_all(&zip_bytes(&mut zip, "images/odm.img.zst")[..]).unwrap()
        } else {
            zip_bytes(&mut zip, "images/odm.img")
        };
        assert_eq!(raw, bytes);
        let script = String::from_utf8(zip_bytes(
            &mut zip,
            "META-INF/com/google/android/update-binary",
        ))
        .unwrap();
        assert!(script.contains(" 8192\n"));
    }
    assert_eq!(detect_file_format(&image).unwrap(), ImageFormat::Sparse);
    engine
        .unpack_partitions_sync(
            "lab",
            &UnpackRequest {
                partitions: vec!["odm.img".into()],
                delete_source: true,
                ..Default::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(fs::read(image).unwrap(), bytes);
}

#[test]
fn zip_error_and_late_cancellation_preserve_destination_and_remove_staging_files() {
    let (tmp, engine, work) = project_fixture(false);
    let dst = tmp.path().join("rom.zip");
    fs::write(&dst, b"previous").unwrap();
    fs::write(work.join("vendor.new.dat.br"), b"data").unwrap();
    let req = PackZipRequest {
        output_path: Some(dst.display().to_string()),
        hybrid_mode: true,
        zstd_threshold_mb: Some(0),
        ..Default::default()
    };
    assert!(matches!(
        engine.pack_rom_zip_sync("lab", &req, &NoopSink::new()),
        Err(CkError::NotFound(_))
    ));
    assert_eq!(fs::read(&dst).unwrap(), b"previous");
    fs::write(work.join("boot.img"), vec![0x20; 1024 * 1024]).unwrap();
    let probe = RecordingCancelSink::new(None);
    engine.pack_rom_zip_sync("lab", &req, &probe).unwrap();
    let checks = probe.checks.load(Ordering::SeqCst);
    fs::write(&dst, b"previous").unwrap();
    for limit in [checks - 5, checks] {
        let sink = RecordingCancelSink::new(Some(limit));
        assert!(matches!(
            engine.pack_rom_zip_sync("lab", &req, &sink),
            Err(CkError::Canceled)
        ));
        assert_eq!(fs::read(&dst).unwrap(), b"previous");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
        assert!(fs::read_dir(&work).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".tmp")));
    }
    let bad_device = PackZipRequest {
        device_code: Some("bad$(id)".into()),
        ..req
    };
    assert!(engine
        .pack_rom_zip_sync("lab", &bad_device, &NoopSink::new())
        .is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"previous");
}

#[test]
fn normal_zip_generates_recovery_metadata_and_preserves_custom_installer() {
    let (tmp, engine, work) = project_fixture(true);
    let sink = NoopSink::new();
    let out = work.join("output");
    fs::create_dir_all(&out).unwrap();
    let src = tmp.path().join("vendor.img");
    let bytes = [0x42; 4096];
    fs::write(&src, bytes).unwrap();
    ck_ota::img_to_sdat_br(&src, &out, "vendor", 4, 3, &sink).unwrap();
    fs::write(out.join("boot.img"), b"raw boot").unwrap();
    let pack = || {
        let zip = engine
            .pack_rom_zip_sync("lab", &PackZipRequest::default(), &sink)
            .unwrap();
        ZipArchive::new(File::open(zip).unwrap()).unwrap()
    };
    let binary = "META-INF/com/google/android/update-binary";
    let script = "META-INF/com/google/android/updater-script";
    let metadata = "META-INF/com/android/metadata";
    {
        let mut zip = pack();
        assert_eq!(zip_bytes(&mut zip, "boot.img"), b"raw boot");
        assert_eq!(zip_bytes(&mut zip, "images/vendor.raw.img"), bytes);
        assert_eq!(
            zip_bytes(&mut zip, "vendor.new.dat.br"),
            fs::read(out.join("vendor.new.dat.br")).unwrap()
        );
        assert!(zip.by_name("vendor.transfer.list").is_ok());
        let edify = String::from_utf8(zip_bytes(&mut zip, script)).unwrap();
        assert!(edify.contains("package_extract_file(\"boot.img\""));
        assert!(edify.contains("images/vendor.raw.img"));
        assert!(zip_bytes(&mut zip, binary).starts_with(b"#!/sbin/sh"));
        assert_eq!(zip_bytes(&mut zip, metadata), b"ota-type=BLOCK\n");
    }
    let custom = [
        (binary, "installer"),
        (script, "custom edify"),
        (metadata, "custom metadata"),
        ("META-INF/config.json", "{}"),
    ];
    for (name, contents) in custom {
        let path = work.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    let mut zip = pack();
    for (name, contents) in custom {
        assert_eq!(zip_bytes(&mut zip, name), contents.as_bytes());
    }
}

#[test]
fn builtin_resize_packs_edits_and_preserves_metadata_before_later_failure() {
    let (_tmp, engine, work) = project_fixture(false);
    let sink = NoopSink::new();
    let dir = work.join("system");
    let img = work.join("system.img");
    let config = work.join("config");
    let req = PackRequest {
        partitions: vec!["system".into()],
        target_fs: Some("ext4".into()),
        ext4_packer: "builtin_resize".into(),
        ext4_keep_origin_size: true,
        remove_source_dir: true,
        ..Default::default()
    };
    fs::create_dir_all(&dir).unwrap();
    fs::write(&img, b"stale").unwrap();
    fs::write(dir.join("edited"), b"new contents").unwrap();
    let mut info = ck_engine::PartsInfoMap::new();
    info.insert(
        "system".into(),
        ck_engine::PartRecord {
            fs_type: Some("ext4".into()),
            origin_size: Some(8 * 1024 * 1024),
            ..Default::default()
        },
    );
    ck_engine::save_parts_info(&config, &info).unwrap();
    engine.pack_partitions_sync("lab", &req, &sink).unwrap();
    assert_eq!(img.metadata().unwrap().len(), 8 * 1024 * 1024);
    assert!(!dir.exists());
    fs::remove_file(config.join("parts_info.json")).unwrap();
    fs::write(work.join("bad.img"), b"unknown").unwrap();
    let unpack = UnpackRequest {
        partitions: vec!["system.img".into(), "bad.img".into()],
        ..Default::default()
    };
    assert!(engine
        .unpack_partitions_sync("lab", &unpack, &sink)
        .is_err());
    assert_eq!(
        ck_engine::load_parts_info(&config)["system"]
            .fs_type
            .as_deref(),
        Some("ext4")
    );
    assert_eq!(fs::read(dir.join("edited")).unwrap(), b"new contents");
    fs::write(dir.join("edited"), vec![9; 9 * 1024 * 1024]).unwrap();
    engine.pack_partitions_sync("lab", &req, &sink).unwrap();
    assert!(img.metadata().unwrap().len() > 9 * 1024 * 1024);
    assert!(!dir.exists());
}

#[test]
fn unavailable_or_failed_f2fs_tools_preserve_image_and_directory() {
    let (_tmp, engine, work) = project_fixture(false);
    let dir = work.join("product");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("edited"), b"edits").unwrap();
    let img = work.join("product.img");
    fs::write(&img, b"old image").unwrap();
    let tools = work.join("tools");
    fs::create_dir(&tools).unwrap();
    let manager = ck_oem::ToolchainManager::new(Some(tools.clone()));
    for tool in ["mkfs.f2fs", "sload.f2fs"] {
        // Invalid executables force failure even on hosts with real system tools.
        for suffix in ["", ".exe"] {
            fs::write(tools.join(format!("{tool}{suffix}")), b"unusable").unwrap();
        }
        let result = ck_engine::pipeline::pack_partitions(
            &engine.settings(),
            &manager,
            "lab",
            &PackRequest {
                partitions: vec!["product".into()],
                target_fs: Some("f2fs".into()),
                remove_source_dir: true,
                ..Default::default()
            },
            &NoopSink::new(),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&img).unwrap(), b"old image");
        assert_eq!(fs::read(dir.join("edited")).unwrap(), b"edits");
        assert!(fs::read_dir(&work).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".tmp")));
    }
}

#[test]
fn layered_workspace_end_to_end_isolation_and_keep_source_archive() {
    let tmp = tempdir().unwrap();
    let mut settings = KitchenSettings::with_work_root(tmp.path().join("work"));
    settings.external_tools_dir = tmp.path().join("no_ext_tools").display().to_string();
    assert_eq!(settings.project_structure, ProjectStructure::Layered);
    let engine = KitchenEngine::new(settings, None);
    let sink = NoopSink::new();

    let created = engine.create_project("layered_lab").unwrap();
    let work_dir = tmp.path().join("work").join("layered_lab");
    assert_eq!(
        created.source_path,
        work_dir.join("source").display().to_string()
    );
    assert_eq!(
        created.images_path,
        work_dir.join("images").display().to_string()
    );
    assert_eq!(
        created.unpacked_path,
        work_dir.join("unpacked").display().to_string()
    );
    assert_eq!(
        created.output_path,
        work_dir.join("output").display().to_string()
    );
    assert_eq!(
        created.dist_path,
        work_dir.join("dist").display().to_string()
    );
    for sub in ["source", "images", "unpacked", "output", "dist", "config"] {
        assert!(work_dir.join(sub).is_dir(), "expected {sub}/ directory");
    }

    // Build an OTA ZIP containing payload.bin + META-INF metadata
    let ota_zip = tmp.path().join("miui_hyperos4.zip");
    {
        let payload = build_minimal_payload_bin(&[("boot", 4096), ("system", 8192)]);
        let mut zw = ZipWriter::new(File::create(&ota_zip).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file("payload.bin", opts).unwrap();
        zw.write_all(&payload).unwrap();
        zw.start_file("META-INF/com/android/metadata", opts)
            .unwrap();
        zw.write_all(b"post-device=songyuan\n").unwrap();
        zw.finish().unwrap();
    }

    // Import with keep_source_archive = true -> keeps archive AND extracts payload.bin into source/
    let imported = engine
        .import_source_sync(
            "layered_lab",
            &ImportRequest {
                source_path: ota_zip.display().to_string(),
                source_name: None,
                auto_unpack: Some(false),
                keep_source_archive: Some(true),
            },
            &sink,
        )
        .unwrap();
    assert!(!imported.is_empty());
    assert!(work_dir.join("source/miui_hyperos4.zip").is_file());
    assert!(work_dir.join("source/payload.bin").is_file());
    assert!(!work_dir.join("payload.bin").exists());

    // Unpack payload.bin -> images/boot.img and images/system.img (isolated from source/payload.bin!)
    let extracted = engine
        .unpack_partitions_sync(
            "layered_lab",
            &UnpackRequest {
                partitions: vec!["source/payload.bin".into()],
                source_kind: Some("payload".into()),
                delete_source: false,
            },
            &sink,
        )
        .unwrap();
    assert_eq!(extracted.len(), 2);
    assert!(work_dir.join("images/boot.img").is_file());
    assert!(work_dir.join("images/system.img").is_file());
    assert!(work_dir.join("source/payload.bin").is_file());

    // Populate unpacked/product with build.prop + APK and pack -> output/product.img
    let prod_dir = work_dir.join("unpacked/product");
    fs::create_dir_all(prod_dir.join("etc")).unwrap();
    fs::create_dir_all(prod_dir.join("priv-app/Demo")).unwrap();
    fs::write(
        prod_dir.join("etc/build.prop"),
        "ro.product.product.device=songyuan\nro.mi.os.version.incremental=OS4.0.9.0\n",
    )
    .unwrap();
    fs::write(prod_dir.join("priv-app/Demo/Demo.apk"), b"PK\x03\x04apk").unwrap();

    // Device info reads unpacked/ seamlessly
    let summary = engine.project_summary("layered_lab").unwrap();
    assert_eq!(summary.device.device.as_deref(), Some("songyuan"));
    assert_eq!(summary.device.os_version.as_deref(), Some("OS4.0.9.0"));

    // APK remove & restore preserves unpacked/product/... path cleanly
    let apk_rel = "unpacked/product/priv-app/Demo/Demo.apk";
    let (removed, backup_cnt) = engine
        .remove_apks("layered_lab", &[apk_rel.into()], true)
        .unwrap();
    assert_eq!((removed, backup_cnt), (1, 1));
    assert!(!work_dir.join(apk_rel).exists());
    let (restored, backup_after) = engine.restore_apks("layered_lab", None).unwrap();
    assert_eq!((restored, backup_after), (1, 0));
    assert!(work_dir.join(apk_rel).is_file());

    // Pack product -> output/product.img (EROFS pure-Rust)
    let packed = engine
        .pack_partitions_sync(
            "layered_lab",
            &PackRequest {
                partitions: vec!["product".into()],
                target_fs: Some("erofs".into()),
                erofs_compression: "lz4".into(),
                remove_source_dir: false,
                ..Default::default()
            },
            &sink,
        )
        .unwrap();
    assert_eq!(packed.len(), 1);
    assert_eq!(packed[0], work_dir.join("output/product.img"));

    // Unpack output/product.img -> unpacked/product/ (isolated from images/ and output/)
    fs::remove_dir_all(&prod_dir).unwrap();
    let unpacked_dir = engine
        .unpack_partitions_sync(
            "layered_lab",
            &UnpackRequest {
                partitions: vec!["out/product.img".into()],
                source_kind: Some("auto".into()),
                delete_source: false,
            },
            &sink,
        )
        .unwrap();
    assert_eq!(unpacked_dir, vec![prod_dir.clone()]);
    assert!(prod_dir.join("etc/build.prop").is_file());

    // scan_partitions reports exact stage tags and ignores source/miui_hyperos4.zip
    let parts = engine.scan_partitions("layered_lab").unwrap();
    assert!(parts
        .iter()
        .any(|p| p.file_name == "payload.bin" && p.stage == "source"));
    assert!(parts
        .iter()
        .any(|p| p.file_name == "boot.img" && p.stage == "images"));
    assert!(parts
        .iter()
        .any(|p| p.file_name == "product" && p.stage == "unpacked"));
    assert!(parts
        .iter()
        .any(|p| p.file_name == "product.img" && p.stage == "output"));
    assert!(!parts.iter().any(|p| p.file_name == "miui_hyperos4.zip"));
}

#[test]
fn pack_rom_zip_isolates_dist_skips_unpacked_dirs_zips_and_dedupes_super_logical_images() {
    let tmp = tempdir().unwrap();
    let engine = KitchenEngine::with_work_root(tmp.path().join("work"));
    let sink = NoopSink::new();
    engine.create_project("zip_safe_lab").unwrap();
    let work_dir = tmp.path().join("work/zip_safe_lab");

    // Seed all stages with realistic artifacts + potential hazards
    fs::write(
        work_dir.join("source/payload.bin"),
        b"CrAU_should_never_pack",
    )
    .unwrap();
    fs::write(
        work_dir.join("source/original_rom.zip"),
        b"PK_should_never_pack",
    )
    .unwrap();
    fs::write(work_dir.join("images/boot.img"), b"STOCK_BOOT").unwrap();
    fs::write(work_dir.join("images/system.img"), b"STOCK_SYSTEM_LOGICAL").unwrap();
    fs::write(work_dir.join("images/vendor.img"), b"STOCK_VENDOR_LOGICAL").unwrap();
    fs::write(work_dir.join("output/super.img"), b"REPACKED_SUPER").unwrap();
    fs::write(work_dir.join("output/boot.img"), b"PATCHED_BOOT").unwrap();
    fs::write(work_dir.join("output/stale.zip"), b"PK_STALE_ZIP").unwrap();
    fs::create_dir_all(work_dir.join("unpacked/system/app")).unwrap();
    fs::write(
        work_dir.join("unpacked/system/app/leak.img"),
        b"UNPACKED_DIR_MUST_NEVER_BE_WALKED",
    )
    .unwrap();
    // Legacy root unpacked directory hazard too
    fs::create_dir_all(work_dir.join("odm/etc")).unwrap();
    fs::write(work_dir.join("odm/etc/leak.txt"), b"LEGACY_UNPACKED_LEAK").unwrap();

    // 1. Auto mode: writes to dist/zip_safe_lab_rom.zip; prefers output/boot.img over images/boot.img;
    //    auto-skips logical system.img & vendor.img because output/super.img is present;
    //    NEVER includes payload.bin, *.zip, or unpacked/ directories!
    let auto_zip = engine
        .pack_rom_zip_sync("zip_safe_lab", &PackZipRequest::default(), &sink)
        .unwrap();
    assert_eq!(auto_zip, work_dir.join("dist/zip_safe_lab_rom.zip"));
    {
        let mut zr = ZipArchive::new(File::open(&auto_zip).unwrap()).unwrap();
        let names: Vec<String> = (0..zr.len())
            .map(|i| zr.by_index_raw(i).unwrap().name().to_string())
            .collect();
        assert!(names.iter().any(|n| n == "boot.img"), "{names:?}");
        assert!(names.iter().any(|n| n == "super.img"), "{names:?}");
        assert_eq!(zip_bytes(&mut zr, "boot.img"), b"PATCHED_BOOT");
        assert_eq!(zip_bytes(&mut zr, "super.img"), b"REPACKED_SUPER");

        // Dynamic logical partitions skipped because super.img is packed
        assert!(!names.iter().any(|n| n == "system.img"), "{names:?}");
        assert!(!names.iter().any(|n| n == "vendor.img"), "{names:?}");
        // Hazards strictly absent
        assert!(
            !names.iter().any(|n| n.contains("payload.bin")),
            "{names:?}"
        );
        assert!(!names.iter().any(|n| n.ends_with(".zip")), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("unpacked")), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("leak")), "{names:?}");
    }

    // 2. Explicit cross-stage selection mode (`images` list): user can pick exact images
    //    e.g. images/boot.img (stock) + output/super.img
    let custom_out = work_dir.join("dist/custom_selected.zip");
    let explicit_zip = engine
        .pack_rom_zip_sync(
            "zip_safe_lab",
            &PackZipRequest {
                output_path: Some(custom_out.display().to_string()),
                hybrid_mode: false,
                device_code: None,
                zstd_threshold_mb: None,
                images: vec!["images/boot.img".into(), "out/super.img".into()],
            },
            &sink,
        )
        .unwrap();
    assert_eq!(explicit_zip, custom_out);
    {
        let mut zr = ZipArchive::new(File::open(&explicit_zip).unwrap()).unwrap();
        assert_eq!(zip_bytes(&mut zr, "boot.img"), b"STOCK_BOOT");
        assert_eq!(zip_bytes(&mut zr, "super.img"), b"REPACKED_SUPER");
    }
}
