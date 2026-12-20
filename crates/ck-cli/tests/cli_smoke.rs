use serde_json::Value;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn cli_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cervine-kitchen-cli"))
}

#[test]
fn util_byte_calc_human_and_json() {
    let json_out = cli_bin()
        .args(["util", "byte-calc", "4", "MiB", "--json"])
        .output()
        .expect("run byte-calc --json");
    assert!(
        json_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&json_out.stdout).expect("valid JSON");
    assert_eq!(parsed["bytes"], 4 * 1024 * 1024);
    assert_eq!(parsed["aligned4k"], 4 * 1024 * 1024);
    assert_eq!(parsed["aligned1m"], 4 * 1024 * 1024);
    assert_eq!(parsed["blocks4k"], 1024);
    assert_eq!(parsed["sectors512"], 8192);
    assert_eq!(parsed["hex"], "0x400000");

    let human_out = cli_bin()
        .args(["util", "byte-calc", "4096", "B"])
        .output()
        .expect("run byte-calc human");
    assert!(human_out.status.success());
    let text = String::from_utf8_lossy(&human_out.stdout);
    assert!(text.contains("0x1000"), "unexpected output: {text}");
    assert!(text.contains("blocks4k"), "unexpected output: {text}");
}

#[test]
fn toolchains_json_lists_builtins_and_externals() {
    let out = cli_bin()
        .args(["toolchains", "--json"])
        .output()
        .expect("run toolchains --json");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tools: Vec<Value> = serde_json::from_slice(&out.stdout).expect("valid JSON array");
    assert!(!tools.is_empty());

    let has_erofs_builtin = tools
        .iter()
        .any(|t| t["name"] == "erofs" && t["builtin"] == true && t["available"] == true);
    assert!(has_erofs_builtin, "missing builtin erofs in {tools:?}");

    let has_external_entry = tools.iter().any(|t| t["builtin"] == false);
    assert!(
        has_external_entry,
        "expected external tool entries in {tools:?}"
    );
}

#[test]
fn fs_pack_erofs_inspect_and_extract_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let src_dir = tmp.path().join("src_system");
    let cfg_dir = tmp.path().join("config");
    let img_path = tmp.path().join("system.erofs.img");
    let ext_dir = tmp.path().join("extracted");
    let ext_cfg_dir = tmp.path().join("extracted_config");

    fs::create_dir_all(src_dir.join("etc")).unwrap();
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::write(
        src_dir.join("etc").join("hello.txt"),
        b"hello cervine erofs!\n",
    )
    .unwrap();
    fs::write(
        src_dir.join("build.prop"),
        b"ro.product.brand=Cervine\nro.build.version.release=15\n",
    )
    .unwrap();

    // Generate sidecar metadata via `fs patch-meta`.
    let patch_out = cli_bin()
        .args([
            "fs",
            "patch-meta",
            src_dir.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--name",
            "system",
            "--json",
        ])
        .output()
        .expect("run fs patch-meta");
    assert!(
        patch_out.status.success(),
        "fs patch-meta failed: {}",
        String::from_utf8_lossy(&patch_out.stderr)
    );
    let patch_json: Value = serde_json::from_slice(&patch_out.stdout).unwrap();
    assert!(patch_json["fsConfig"]["added"].as_u64().unwrap() >= 3);

    // Pack EROFS image with `--lz4`.
    let pack_out = cli_bin()
        .args([
            "fs",
            "pack-erofs",
            src_dir.to_str().unwrap(),
            img_path.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--name",
            "system",
            "--lz4",
            "--json",
        ])
        .output()
        .expect("run fs pack-erofs");
    assert!(
        pack_out.status.success(),
        "fs pack-erofs failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["block_size"], 4096);
    assert!(img_path.is_file());

    // Inspect packed image with `--sha256 --json`.
    let inspect_out = cli_bin()
        .args(["inspect", img_path.to_str().unwrap(), "--sha256", "--json"])
        .output()
        .expect("run inspect");
    assert!(
        inspect_out.status.success(),
        "inspect failed: {}",
        String::from_utf8_lossy(&inspect_out.stderr)
    );
    let inspect_json: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(inspect_json["format"], "erofs");
    let sha = inspect_json["sha256"].as_str().expect("sha256 string");
    assert_eq!(sha.len(), 64);

    // Auto-detect and extract EROFS image.
    let extract_out = cli_bin()
        .args([
            "fs",
            "extract",
            img_path.to_str().unwrap(),
            ext_dir.to_str().unwrap(),
            "--config-dir",
            ext_cfg_dir.to_str().unwrap(),
            "--name",
            "system",
            "--json",
        ])
        .output()
        .expect("run fs extract");
    assert!(
        extract_out.status.success(),
        "fs extract failed: {}",
        String::from_utf8_lossy(&extract_out.stderr)
    );
    let extract_json: Value = serde_json::from_slice(&extract_out.stdout).unwrap();
    assert_eq!(extract_json["format"], "erofs");
    assert_eq!(extract_json["summary"]["files"], 2);

    let extracted_hello = fs::read(ext_dir.join("etc").join("hello.txt")).unwrap();
    assert_eq!(extracted_hello, b"hello cervine erofs!\n");
    let extracted_prop = fs::read(ext_dir.join("build.prop")).unwrap();
    assert_eq!(
        extracted_prop,
        b"ro.product.brand=Cervine\nro.build.version.release=15\n"
    );
    assert!(ext_cfg_dir.join("system_fs_config").is_file());
    assert!(ext_cfg_dir.join("system_file_contexts").is_file());
}

#[test]
fn sparse_img2simg_and_simg2img_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let raw_in = tmp.path().join("raw_in.img");
    let sparse_path = tmp.path().join("out.sparse.img");
    let raw_out = tmp.path().join("raw_out.img");

    let mut data = vec![0u8; 4096 * 4];
    data[..16].copy_from_slice(b"CERVINE_SPARSE!!");
    data[4096 * 2..4096 * 2 + 4].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    fs::write(&raw_in, &data).unwrap();

    let to_sparse = cli_bin()
        .args([
            "sparse",
            "img2simg",
            raw_in.to_str().unwrap(),
            sparse_path.to_str().unwrap(),
            "--block-size",
            "4096",
            "--json",
        ])
        .output()
        .expect("run img2simg");
    assert!(
        to_sparse.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&to_sparse.stderr)
    );
    let sparse_info: Value = serde_json::from_slice(&to_sparse.stdout).unwrap();
    assert_eq!(sparse_info["rawSize"], data.len() as u64);

    let to_raw = cli_bin()
        .args([
            "sparse",
            "simg2img",
            sparse_path.to_str().unwrap(),
            raw_out.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("run simg2img");
    assert!(
        to_raw.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&to_raw.stderr)
    );
    assert_eq!(fs::read(&raw_out).unwrap(), data);
}

#[test]
fn util_fstab_and_selinux_commands() {
    let tmp = tempdir().expect("tempdir");
    let fstab_path = tmp.path().join("fstab.qcom");
    fs::write(
        &fstab_path,
        "/dev/block/by-name/system /system ext4 ro,barrier=1 wait,avb=vbmeta,logical\n",
    )
    .unwrap();

    let fstab_out = cli_bin()
        .args([
            "util",
            "fstab",
            fstab_path.to_str().unwrap(),
            "--mode",
            "strip_avb",
            "--json",
        ])
        .output()
        .expect("run util fstab");
    assert!(fstab_out.status.success());
    let fstab_json: Value = serde_json::from_slice(&fstab_out.stdout).unwrap();
    assert_eq!(fstab_json["written"], false);
    assert_eq!(fstab_json["changedLines"], 1);
    assert!(!fstab_json["preview"].as_str().unwrap().contains("avb="));

    let avc_path = tmp.path().join("avc.log");
    fs::write(
        &avc_path,
        "avc: denied { read open } for pid=100 scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file permissive=1\n",
    )
    .unwrap();

    let audit_out = cli_bin()
        .args([
            "util",
            "selinux-audit",
            avc_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("run util selinux-audit");
    assert!(audit_out.status.success());
    let audit_json: Value = serde_json::from_slice(&audit_out.stdout).unwrap();
    assert_eq!(audit_json["rule_count"], 1);
    assert!(audit_json["te_rules"]
        .as_str()
        .unwrap()
        .contains("allow init vendor_file:file"));

    let te_path = tmp.path().join("custom.te");
    fs::write(&te_path, "allow init vendor_file:file { read open };\n").unwrap();
    let cil_out = cli_bin()
        .args(["util", "te2cil", te_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run util te2cil");
    assert!(cil_out.status.success());
    let cil_json: Value = serde_json::from_slice(&cil_out.stdout).unwrap();
    assert!(cil_json["cil"]
        .as_str()
        .unwrap()
        .contains("(allow init vendor_file (file (read open)))"));
}

#[test]
fn mcp_stdio_initialize_and_tools_list() {
    let tmp = tempdir().expect("tempdir");
    let mut child = cli_bin()
        .args(["mcp", "--work-root", tmp.path().to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp server");

    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#
        )
        .unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"ping"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"tools/call","params":{{"name":"missing"}}}}"#
        )
        .unwrap();
        // Notification without `id` should produce no response line.
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"list_toolchains","arguments":{{}}}}}}"#
        )
        .unwrap();
        stdin.flush().unwrap();
    }

    let output = child.wait_with_output().expect("wait mcp");
    assert!(
        output.status.success(),
        "mcp stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout_text = String::from_utf8(output.stdout).expect("utf8 stdout");
    let lines: Vec<&str> = stdout_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        3,
        "expected 3 JSON-RPC responses, got: {stdout_text}"
    );

    let init_resp: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(init_resp["jsonrpc"], "2.0");
    assert_eq!(init_resp["id"], 1);
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "cervine-kitchen");

    let list_resp: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(list_resp["id"], 2);
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"list_projects"));
    assert!(names.contains(&"inspect_file"));
    assert!(names.contains(&"list_toolchains"));

    let call_resp: Value = serde_json::from_str(lines[2]).unwrap();
    assert_eq!(call_resp["id"], 3);
    assert_eq!(call_resp["result"]["isError"], false);
}

#[test]
fn missing_file_returns_not_found_exit_code() {
    let tmp = tempdir().expect("tempdir");
    let missing = tmp.path().join("does_not_exist.img");
    let out = cli_bin()
        .args(["inspect", missing.to_str().unwrap()])
        .output()
        .expect("run inspect missing");
    assert!(!out.status.success());
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn fs_pack_ext4_inspect_and_extract_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let src_dir = tmp.path().join("src_vendor");
    let cfg_dir = tmp.path().join("config");
    let img_path = tmp.path().join("vendor.ext4.img");
    let ext_dir = tmp.path().join("extracted");
    let ext_cfg_dir = tmp.path().join("extracted_config");

    fs::create_dir_all(src_dir.join("etc")).unwrap();
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::write(
        src_dir.join("etc").join("fstab.qcom"),
        b"/dev/block/by-name/vendor /vendor ext4 ro wait\n",
    )
    .unwrap();
    fs::write(src_dir.join("build.prop"), b"ro.vendor.build.id=CK15\n").unwrap();

    let patch_out = cli_bin()
        .args([
            "fs",
            "patch-meta",
            src_dir.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--name",
            "vendor",
            "--json",
        ])
        .output()
        .expect("run fs patch-meta");
    assert!(
        patch_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&patch_out.stderr)
    );

    let pack_out = cli_bin()
        .args([
            "fs",
            "pack-ext4",
            src_dir.to_str().unwrap(),
            img_path.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--name",
            "vendor",
            "--mount-point",
            "/vendor",
            "--volume-name",
            "vendor",
            "--utc",
            "1700000000",
            "--json",
        ])
        .output()
        .expect("run fs pack-ext4");
    assert!(
        pack_out.status.success(),
        "fs pack-ext4 failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["block_size"], 4096);
    assert_eq!(pack_json["volume_name"], "vendor");
    assert_eq!(pack_json["last_mounted"], "/vendor");

    let inspect_out = cli_bin()
        .args(["inspect", img_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run inspect");
    assert!(
        inspect_out.status.success(),
        "inspect failed: {}",
        String::from_utf8_lossy(&inspect_out.stderr)
    );
    let inspect_json: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(inspect_json["format"], "ext4");

    let extract_out = cli_bin()
        .args([
            "fs",
            "extract",
            img_path.to_str().unwrap(),
            ext_dir.to_str().unwrap(),
            "--config-dir",
            ext_cfg_dir.to_str().unwrap(),
            "--name",
            "vendor",
            "--json",
        ])
        .output()
        .expect("run fs extract ext4");
    assert!(
        extract_out.status.success(),
        "fs extract ext4 failed: {}",
        String::from_utf8_lossy(&extract_out.stderr)
    );
    let extract_json: Value = serde_json::from_slice(&extract_out.stdout).unwrap();
    assert_eq!(extract_json["format"], "ext4");
    assert_eq!(extract_json["summary"]["files"], 2);
    assert_eq!(
        fs::read(ext_dir.join("etc").join("fstab.qcom")).unwrap(),
        b"/dev/block/by-name/vendor /vendor ext4 ro wait\n"
    );
    assert_eq!(
        fs::read(ext_dir.join("build.prop")).unwrap(),
        b"ro.vendor.build.id=CK15\n"
    );

    let repair_out = cli_bin()
        .args(["fs", "repair-symlinks", ext_dir.to_str().unwrap(), "--json"])
        .output()
        .expect("run fs repair-symlinks");
    assert!(
        repair_out.status.success(),
        "fs repair-symlinks failed: {}",
        String::from_utf8_lossy(&repair_out.stderr)
    );
    let repair_json: Value = serde_json::from_slice(&repair_out.stdout).unwrap();
    assert_eq!(repair_json["repairedCount"], 0);
}

#[test]
fn fs_pack_erofs_lz4hc_level9_and_extract_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let src_dir = tmp.path().join("src_product");
    let cfg_dir = tmp.path().join("config");
    let img_path = tmp.path().join("product.erofs.img");
    let ext_dir = tmp.path().join("extracted");
    let ext_cfg_dir = tmp.path().join("extracted_config");

    fs::create_dir_all(src_dir.join("etc")).unwrap();
    fs::create_dir_all(&cfg_dir).unwrap();
    let repeatable = b"Cervine Kitchen EROFS LZ4HC level 9 compression test payload.\n".repeat(400);
    fs::write(src_dir.join("etc").join("large.txt"), &repeatable).unwrap();

    let patch_out = cli_bin()
        .args([
            "fs",
            "patch-meta",
            src_dir.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--name",
            "product",
        ])
        .output()
        .expect("run fs patch-meta");
    assert!(patch_out.status.success());

    let pack_out = cli_bin()
        .args([
            "fs",
            "pack-erofs",
            src_dir.to_str().unwrap(),
            img_path.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--name",
            "product",
            "--compression",
            "lz4hc",
            "--level",
            "9",
            "--json",
        ])
        .output()
        .expect("run fs pack-erofs lz4hc");
    assert!(
        pack_out.status.success(),
        "fs pack-erofs lz4hc failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["block_size"], 4096);

    let extract_out = cli_bin()
        .args([
            "fs",
            "extract",
            img_path.to_str().unwrap(),
            ext_dir.to_str().unwrap(),
            "--config-dir",
            ext_cfg_dir.to_str().unwrap(),
            "--name",
            "product",
            "--json",
        ])
        .output()
        .expect("run fs extract erofs");
    assert!(
        extract_out.status.success(),
        "fs extract failed: {}",
        String::from_utf8_lossy(&extract_out.stderr)
    );
    assert_eq!(
        fs::read(ext_dir.join("etc").join("large.txt")).unwrap(),
        repeatable
    );
}

#[test]
fn project_end_to_end_pipeline_create_pack_super_zip_delete() {
    let tmp = tempdir().expect("tempdir");
    let work_root = tmp.path().to_str().unwrap();

    // 1. project create
    let create_out = cli_bin()
        .args([
            "project",
            "create",
            "demo_rom",
            "--work-root",
            work_root,
            "--json",
        ])
        .output()
        .expect("project create");
    assert!(
        create_out.status.success(),
        "project create failed: {}",
        String::from_utf8_lossy(&create_out.stderr)
    );
    let create_json: Value = serde_json::from_slice(&create_out.stdout).unwrap();
    assert_eq!(create_json["name"], "demo_rom");

    // Verify project list sees it
    let list_out = cli_bin()
        .args(["project", "list", "--work-root", work_root, "--json"])
        .output()
        .expect("project list");
    assert!(list_out.status.success());
    let list_json: Vec<Value> = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json.len(), 1);
    assert_eq!(list_json[0]["name"], "demo_rom");

    // Populate an unpacked partition directory inside the project
    let part_dir = tmp.path().join("demo_rom").join("system");
    fs::create_dir_all(part_dir.join("etc")).unwrap();
    fs::write(
        part_dir.join("build.prop"),
        b"ro.product.brand=Cervine\nro.product.device=songyuan\nro.build.version.release=15\n",
    )
    .unwrap();
    fs::write(part_dir.join("etc").join("hosts"), b"127.0.0.1 localhost\n").unwrap();

    // 2. project summary & partitions
    let sum_out = cli_bin()
        .args([
            "project",
            "summary",
            "demo_rom",
            "--work-root",
            work_root,
            "--json",
        ])
        .output()
        .expect("project summary");
    assert!(
        sum_out.status.success(),
        "project summary failed: {}",
        String::from_utf8_lossy(&sum_out.stderr)
    );
    let sum_json: Value = serde_json::from_slice(&sum_out.stdout).unwrap();
    assert_eq!(sum_json["project"], "demo_rom");
    assert_eq!(sum_json["device"]["brand"], "Cervine");

    // 3. project pack (erofs)
    let pack_out = cli_bin()
        .args([
            "project",
            "pack",
            "demo_rom",
            "--partitions",
            "system",
            "--target-fs",
            "erofs",
            "--erofs-compression",
            "lz4hc",
            "--erofs-level",
            "9",
            "--output-format",
            "raw",
            "--work-root",
            work_root,
            "--json",
        ])
        .output()
        .expect("project pack");
    assert!(
        pack_out.status.success(),
        "project pack failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["count"], 1);

    // 4. project pack-super
    let super_out = cli_bin()
        .args([
            "project",
            "pack-super",
            "demo_rom",
            "--partitions",
            "system",
            "--group",
            "qti_dynamic_partitions",
            "--size",
            "0",
            "--slot-mode",
            "virtual_ab",
            "--sparse",
            "--readonly",
            "--work-root",
            work_root,
            "--json",
        ])
        .output()
        .expect("project pack-super");
    assert!(
        super_out.status.success(),
        "project pack-super failed: {}",
        String::from_utf8_lossy(&super_out.stderr)
    );
    let super_json: Value = serde_json::from_slice(&super_out.stdout).unwrap();
    assert_eq!(super_json["sparse"], true);
    assert!(super_json["partitions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "system_a"));

    // 5. project pack-zip
    let zip_path = tmp.path().join("demo_rom_release.zip");
    let zip_out = cli_bin()
        .args([
            "project",
            "pack-zip",
            "demo_rom",
            "--output",
            zip_path.to_str().unwrap(),
            "--hybrid",
            "--device-code",
            "songyuan",
            "--zstd-threshold-mb",
            "200",
            "--work-root",
            work_root,
            "--json",
        ])
        .output()
        .expect("project pack-zip");
    assert!(
        zip_out.status.success(),
        "project pack-zip failed: {}",
        String::from_utf8_lossy(&zip_out.stderr)
    );
    let zip_json: Value = serde_json::from_slice(&zip_out.stdout).unwrap();
    assert_eq!(zip_json["hybrid"], true);
    assert!(zip_json["sizeBytes"].as_u64().unwrap() > 0);
    assert!(zip_path.is_file());

    // 6. project delete
    let del_out = cli_bin()
        .args([
            "project",
            "delete",
            "demo_rom",
            "--work-root",
            work_root,
            "--json",
        ])
        .output()
        .expect("project delete");
    assert!(
        del_out.status.success(),
        "project delete failed: {}",
        String::from_utf8_lossy(&del_out.stderr)
    );
    let del_json: Value = serde_json::from_slice(&del_out.stdout).unwrap();
    assert_eq!(del_json["deleted"], true);
    assert!(!tmp.path().join("demo_rom").exists());
}

#[test]
fn compress_zstd_and_brotli_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let src = tmp.path().join("sample.bin");
    let payload = b"Cervine Kitchen CLI compression verification payload 0123456789\n".repeat(256);
    fs::write(&src, &payload).unwrap();

    // Zstd pack + auto-detect unpack
    let zst_path = tmp.path().join("sample.bin.zst");
    let zst_out = tmp.path().join("sample_from_zst.bin");
    let pack_zst = cli_bin()
        .args([
            "compress",
            "pack",
            src.to_str().unwrap(),
            zst_path.to_str().unwrap(),
            "--algo",
            "zstd",
            "--level",
            "5",
            "--json",
        ])
        .output()
        .expect("compress pack zstd");
    assert!(
        pack_zst.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&pack_zst.stderr)
    );
    let pack_zst_json: Value = serde_json::from_slice(&pack_zst.stdout).unwrap();
    assert_eq!(pack_zst_json["algo"], "zstd");

    let unpack_zst = cli_bin()
        .args([
            "compress",
            "unpack",
            zst_path.to_str().unwrap(),
            zst_out.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("compress unpack zstd");
    assert!(
        unpack_zst.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&unpack_zst.stderr)
    );
    assert_eq!(fs::read(&zst_out).unwrap(), payload);

    // Brotli pack + auto-detect unpack (via .br extension)
    let br_path = tmp.path().join("sample.bin.br");
    let br_out = tmp.path().join("sample_from_br.bin");
    let pack_br = cli_bin()
        .args([
            "compress",
            "pack",
            src.to_str().unwrap(),
            br_path.to_str().unwrap(),
            "--algo",
            "brotli",
            "--level",
            "4",
            "--json",
        ])
        .output()
        .expect("compress pack brotli");
    assert!(
        pack_br.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&pack_br.stderr)
    );
    let unpack_br = cli_bin()
        .args([
            "compress",
            "unpack",
            br_path.to_str().unwrap(),
            br_out.to_str().unwrap(),
            "--algo",
            "auto",
            "--json",
        ])
        .output()
        .expect("compress unpack brotli");
    assert!(
        unpack_br.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&unpack_br.stderr)
    );
    assert_eq!(fs::read(&br_out).unwrap(), payload);
}

#[test]
fn cpio_pack_and_extract_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let src_dir = tmp.path().join("ramdisk_src");
    fs::create_dir_all(src_dir.join("sbin")).unwrap();
    fs::write(
        src_dir.join("init.rc"),
        b"on early-init\n    start ueventd\n",
    )
    .unwrap();
    fs::write(src_dir.join("sbin").join("adbd"), b"\x7fELFdummy").unwrap();

    let cpio_path = tmp.path().join("ramdisk.cpio");
    let pack_out = cli_bin()
        .args([
            "cpio",
            "pack",
            src_dir.to_str().unwrap(),
            cpio_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("cpio pack");
    assert!(
        pack_out.status.success(),
        "cpio pack failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert!(pack_json["sizeBytes"].as_u64().unwrap() > 0);

    let ext_dir = tmp.path().join("ramdisk_ext");
    let manifest_path = tmp.path().join("cpio_manifest.json");
    let ext_out = cli_bin()
        .args([
            "cpio",
            "extract",
            cpio_path.to_str().unwrap(),
            ext_dir.to_str().unwrap(),
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("cpio extract");
    assert!(
        ext_out.status.success(),
        "cpio extract failed: {}",
        String::from_utf8_lossy(&ext_out.stderr)
    );
    let ext_json: Value = serde_json::from_slice(&ext_out.stdout).unwrap();
    assert!(ext_json["entryCount"].as_u64().unwrap() >= 3);
    assert!(manifest_path.is_file());
    assert_eq!(
        fs::read(ext_dir.join("init.rc")).unwrap(),
        b"on early-init\n    start ueventd\n"
    );
    assert_eq!(
        fs::read(ext_dir.join("sbin").join("adbd")).unwrap(),
        b"\x7fELFdummy"
    );
}

#[test]
fn oem_pack_mpk_inspect_mpk_and_rkaf_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let mpk_src = tmp.path().join("mpk_src");
    fs::create_dir_all(mpk_src.join("scripts")).unwrap();
    fs::write(mpk_src.join("info.json"), b"{\"name\":\"cervine\"}\n").unwrap();
    fs::write(
        mpk_src.join("scripts").join("run.sh"),
        b"#!/bin/sh\necho ok\n",
    )
    .unwrap();

    let mpk_path = tmp.path().join("plugin.mpk");
    let pack_out = cli_bin()
        .args([
            "oem",
            "pack-mpk",
            mpk_src.to_str().unwrap(),
            mpk_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("oem pack-mpk");
    assert!(
        pack_out.status.success(),
        "oem pack-mpk failed: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let pack_json: Value = serde_json::from_slice(&pack_out.stdout).unwrap();
    assert_eq!(pack_json["entryCount"], 2);

    let inspect_out = cli_bin()
        .args(["oem", "inspect-mpk", mpk_path.to_str().unwrap(), "--json"])
        .output()
        .expect("oem inspect-mpk");
    assert!(
        inspect_out.status.success(),
        "oem inspect-mpk failed: {}",
        String::from_utf8_lossy(&inspect_out.stderr)
    );
    let entries: Vec<Value> = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|e| e["path"] == "info.json"));

    // Also verify RKAF pack + oem unpack auto-detection
    let boot_blob = tmp.path().join("boot.img");
    fs::write(&boot_blob, b"RKAF_BOOT_PAYLOAD_DATA").unwrap();
    let rkaf_path = tmp.path().join("update.rkaf.img");
    let entry_spec = format!("boot:Image/boot.img={}", boot_blob.display());
    let rkaf_pack = cli_bin()
        .args([
            "oem",
            "pack-rkaf",
            rkaf_path.to_str().unwrap(),
            "--entry",
            &entry_spec,
            "--json",
        ])
        .output()
        .expect("oem pack-rkaf");
    assert!(
        rkaf_pack.status.success(),
        "oem pack-rkaf failed: {}",
        String::from_utf8_lossy(&rkaf_pack.stderr)
    );

    let rkaf_ext = tmp.path().join("rkaf_out");
    let rkaf_unpack = cli_bin()
        .args([
            "oem",
            "unpack",
            rkaf_path.to_str().unwrap(),
            rkaf_ext.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("oem unpack rkaf");
    assert!(
        rkaf_unpack.status.success(),
        "oem unpack rkaf failed: {}",
        String::from_utf8_lossy(&rkaf_unpack.stderr)
    );
    let rkaf_json: Value = serde_json::from_slice(&rkaf_unpack.stdout).unwrap();
    assert_eq!(rkaf_json["format"], "rkaf");
    assert_eq!(rkaf_json["count"], 1);
}

#[test]
fn util_vbmeta_inspect_and_patch() {
    let tmp = tempdir().expect("tempdir");
    let vbmeta_path = tmp.path().join("vbmeta.img");

    let mut hdr = vec![0u8; 256];
    hdr[0..4].copy_from_slice(b"AVB0");
    hdr[4..8].copy_from_slice(&1u32.to_be_bytes()); // libavb major = 1
    hdr[8..12].copy_from_slice(&2u32.to_be_bytes()); // libavb minor = 2
    hdr[28..32].copy_from_slice(&2u32.to_be_bytes()); // algorithm_type = 2
    hdr[112..120].copy_from_slice(&7u64.to_be_bytes()); // rollback_index = 7
    hdr[120..124].copy_from_slice(&0u32.to_be_bytes()); // flags = 0
    hdr[128..141].copy_from_slice(b"avbtool 1.2.0");
    fs::write(&vbmeta_path, &hdr).unwrap();

    let inspect_out = cli_bin()
        .args([
            "util",
            "vbmeta-inspect",
            vbmeta_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("util vbmeta-inspect");
    assert!(
        inspect_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&inspect_out.stderr)
    );
    let info: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(info["magic"], "AVB0");
    assert_eq!(info["libavb_version_major"], 1);
    assert_eq!(info["libavb_version_minor"], 2);
    assert_eq!(info["rollback_index"], 7);
    assert_eq!(info["flags"], 0);
    assert_eq!(info["hashtree_disabled"], false);
    assert_eq!(info["verification_disabled"], false);
    assert_eq!(info["release_string"], "avbtool 1.2.0");

    let patch_out = cli_bin()
        .args([
            "util",
            "vbmeta-patch",
            vbmeta_path.to_str().unwrap(),
            "--flags",
            "3",
            "--json",
        ])
        .output()
        .expect("util vbmeta-patch");
    assert!(
        patch_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&patch_out.stderr)
    );
    let patched: Value = serde_json::from_slice(&patch_out.stdout).unwrap();
    assert_eq!(patched["flags"], 3);
    assert_eq!(patched["hashtree_disabled"], true);
    assert_eq!(patched["verification_disabled"], true);
}

#[test]
fn sdat_from_img_help_and_transfer_list_version() {
    let help = cli_bin()
        .args(["sdat", "from-img", "--help"])
        .output()
        .unwrap();
    assert!(
        help.status.success(),
        "{}",
        String::from_utf8_lossy(&help.stderr)
    );
    assert!(String::from_utf8_lossy(&help.stdout).contains("--dat-version"));

    let tmp = tempdir().unwrap();
    let img = tmp.path().join("system.img");
    fs::write(&img, [0x42; 4096]).unwrap();
    let out = cli_bin()
        .args(["sdat", "from-img"])
        .arg(img)
        .arg(tmp.path())
        .args(["--name", "system", "--dat-version", "3", "--no-brotli"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let list = fs::read_to_string(tmp.path().join("system.transfer.list")).unwrap();
    assert_eq!(list.lines().next(), Some("3"));
}

#[test]
fn compression_in_place_and_failed_decode_preserve_data() {
    let tmp = tempdir().unwrap();
    for (codec, name) in [("zstd", "sample"), ("brotli", "sample.br")] {
        let path = tmp.path().join(name);
        let data = b"uncompressed content".repeat(500);
        fs::write(&path, &data).unwrap();
        for (cmd, algo) in [("pack", codec), ("unpack", "auto")] {
            let out = cli_bin()
                .args(["compress", cmd])
                .arg(&path)
                .arg(&path)
                .args(["--algo", algo])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        assert_eq!(fs::read(&path).unwrap(), data);
        let out = cli_bin()
            .args(["compress", "unpack"])
            .arg(&path)
            .arg(&path)
            .args(["--algo", "zstd"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}
