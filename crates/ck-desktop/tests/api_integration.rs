use ck_desktop::{build_router, AppState, ServerOptions, WindowCommand, WindowController};
use ck_engine::KitchenEngine;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct TestServer {
    addr: SocketAddr,
    _shutdown: tokio::sync::oneshot::Sender<()>,
}

impl TestServer {
    async fn start(state: AppState, options: ServerOptions) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = build_router(state, options);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        Self {
            addr,
            _shutdown: tx,
        }
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        extra_headers: &[(&str, &str)],
    ) -> HttpResponse {
        let mut stream = TcpStream::connect(self.addr).await.unwrap();
        let body_bytes = body
            .map(|v| serde_json::to_vec(v).unwrap())
            .unwrap_or_default();

        let mut req =
            format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        if body.is_some() {
            req.push_str("Content-Type: application/json\r\n");
        }
        for (k, v) in extra_headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str(&format!("Content-Length: {}\r\n\r\n", body_bytes.len()));

        stream.write_all(req.as_bytes()).await.unwrap();
        if !body_bytes.is_empty() {
            stream.write_all(&body_bytes).await.unwrap();
        }
        stream.flush().await.unwrap();

        let mut raw = Vec::new();
        match stream.read_to_end(&mut raw).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && !raw.is_empty() => {}
            Err(e) => panic!("failed to read HTTP response: {e}"),
        }
        parse_http_response(&raw)
    }

    async fn get(&self, path: &str) -> HttpResponse {
        self.request("GET", path, None, &[]).await
    }

    async fn post(&self, path: &str, body: Value) -> HttpResponse {
        self.request("POST", path, Some(&body), &[]).await
    }

    async fn put(&self, path: &str, body: Value) -> HttpResponse {
        self.request("PUT", path, Some(&body), &[]).await
    }

    async fn delete(&self, path: &str) -> HttpResponse {
        self.request("DELETE", path, None, &[]).await
    }
}

struct HttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "expected JSON body (status={}): {e}\nraw={}",
                self.status,
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn parse_http_response(raw: &[u8]) -> HttpResponse {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("missing HTTP header terminator");
    let head = std::str::from_utf8(&raw[..split]).expect("valid UTF-8 headers");
    let body = &raw[split + 4..];

    let mut lines = head.lines();
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .expect("numeric status");

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let decoded = if headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        decode_chunked(body)
    } else {
        body.to_vec()
    };

    HttpResponse {
        status,
        headers,
        body: decoded,
    }
}

fn decode_chunked(mut input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = input.windows(2).position(|w| w == b"\r\n") {
        let len_str = std::str::from_utf8(&input[..pos])
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .trim();
        let len = usize::from_str_radix(len_str, 16).unwrap_or(0);
        input = &input[pos + 2..];
        if len == 0 {
            break;
        }
        let take = len.min(input.len());
        out.extend_from_slice(&input[..take]);
        input = &input[take..];
        if input.starts_with(b"\r\n") {
            input = &input[2..];
        }
    }
    out
}

/// Reads a single unmasked server-to-client WebSocket text frame.
async fn read_ws_text_frame(stream: &mut TcpStream) -> String {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await.unwrap();
    let opcode = header[0] & 0x0F;
    assert_eq!(opcode, 0x1, "expected WebSocket text frame");
    let masked = (header[1] & 0x80) != 0;
    assert!(!masked, "server WebSocket frames must not be masked");

    let len7 = (header[1] & 0x7F) as u64;
    let payload_len: usize = match len7 {
        0..=125 => len7 as usize,
        126 => {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext).await.unwrap();
            u16::from_be_bytes(ext) as usize
        }
        127 => {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext).await.unwrap();
            u64::from_be_bytes(ext) as usize
        }
        _ => unreachable!(),
    };

    let mut payload = vec![0u8; payload_len];
    stream.read_exact(&mut payload).await.unwrap();
    String::from_utf8(payload).unwrap()
}

fn new_test_engine(root: PathBuf) -> Arc<KitchenEngine> {
    let cfg = root.join(".settings.json");
    let work = root.join("work");
    let engine = KitchenEngine::new(ck_engine::KitchenSettings::with_work_root(work), Some(cfg));
    Arc::new(engine)
}

#[tokio::test]
async fn health_settings_toolchains_and_window_controls() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let (tx, rx) = mpsc::channel();
    let state = AppState::new(
        Arc::clone(&engine),
        true,
        Some(WindowController::from_channel(tx)),
        None,
    );
    let server = TestServer::start(state, ServerOptions::default()).await;

    // GET /api/health
    let res = server.get("/api/health").await;
    assert_eq!(res.status, 200);
    let body = res.json();
    assert_eq!(body["ok"], true);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["platform"], std::env::consts::OS);
    assert_eq!(body["arch"], std::env::consts::ARCH);
    assert_eq!(body["frameless"], true);
    assert!(body["workRoot"].as_str().unwrap().contains("work"));

    // POST /api/window/action
    for (action, expected) in [
        ("minimize", WindowCommand::Minimize),
        ("maximize", WindowCommand::MaximizeToggle),
        ("drag", WindowCommand::DragWindow),
        ("close", WindowCommand::Close),
    ] {
        let r = server
            .post("/api/window/action", json!({ "action": action }))
            .await;
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["ok"], true);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), expected);
    }

    let bad_action = server
        .post("/api/window/action", json!({ "action": "teleport" }))
        .await;
    assert_eq!(bad_action.status, 400);
    assert_eq!(bad_action.json()["ok"], false);

    // GET /api/settings & PUT /api/settings
    let s1 = server.get("/api/settings").await;
    assert_eq!(s1.status, 200);
    let s1_json = s1.json();
    assert_eq!(s1_json["projectStructure"], "layered");
    assert_eq!(s1_json["keepImportedArchive"], false);
    assert_eq!(s1_json["autoUnpack"], false);
    assert_eq!(s1_json["selinuxPatch"], true);

    let s2 = server
        .put(
            "/api/settings",
            json!({
                "projectStructure": "split",
                "autoUnpack": true,
                "threads": 6
            }),
        )
        .await;
    assert_eq!(s2.status, 200);
    let s2_json = s2.json();
    assert_eq!(s2_json["projectStructure"], "split");
    assert_eq!(s2_json["autoUnpack"], true);
    assert_eq!(s2_json["threads"], 6);
    assert_eq!(s2_json["selinuxPatch"], true);

    // GET /api/toolchains
    let tc = server.get("/api/toolchains").await;
    assert_eq!(tc.status, 200);
    let tools = tc.json()["tools"].as_array().unwrap().clone();
    assert!(!tools.is_empty());
    assert!(tools
        .iter()
        .any(|t| t["builtin"] == true && t["available"] == true));
}

#[tokio::test]
async fn project_crud_partitions_and_apks() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    // Initial project list is empty
    let list0 = server.get("/api/projects").await;
    assert_eq!(list0.status, 200);
    assert_eq!(list0.json()["projects"].as_array().unwrap().len(), 0);
    assert!(list0.json()["activeProject"].is_null());

    // Create project
    let created = server
        .post("/api/projects", json!({ "name": "alpha_rom" }))
        .await;
    assert_eq!(created.status, 200);
    assert_eq!(created.json()["project"]["name"], "alpha_rom");

    // Duplicate project -> 409 Conflict
    let dup = server
        .post("/api/projects", json!({ "name": "alpha_rom" }))
        .await;
    assert_eq!(dup.status, 409);
    assert_eq!(dup.json()["ok"], false);

    // Path traversal name -> 400 Bad Request
    let bad = server
        .post("/api/projects", json!({ "name": "../escape" }))
        .await;
    assert_eq!(bad.status, 400);
    assert_eq!(bad.json()["ok"], false);

    // Create second project and test select
    let created2 = server
        .post("/api/projects", json!({ "name": "beta_rom" }))
        .await;
    assert_eq!(created2.status, 200);

    let sel = server
        .post("/api/projects/select", json!({ "name": "alpha_rom" }))
        .await;
    assert_eq!(sel.status, 200);
    assert_eq!(sel.json()["activeProject"], "alpha_rom");

    // Seed a dummy partition file + unpacked dir to inspect & delete
    let alpha_work = dir.path().join("work").join("alpha_rom");
    fs::write(alpha_work.join("vbmeta.img"), {
        let mut buf = vec![0u8; 256];
        buf[0..4].copy_from_slice(b"AVB0");
        buf
    })
    .unwrap();

    // GET /api/projects/{name}/summary
    let summary = server.get("/api/projects/alpha_rom/summary").await;
    assert_eq!(summary.status, 200);
    let sum_json = summary.json();
    assert_eq!(sum_json["project"], "alpha_rom");
    assert!(!sum_json["partitions"].as_array().unwrap().is_empty());

    // GET /api/projects/{name}/partitions
    let parts = server.get("/api/projects/alpha_rom/partitions").await;
    assert_eq!(parts.status, 200);
    let parts_arr = parts.json()["partitions"].as_array().unwrap().clone();
    assert!(parts_arr.iter().any(|p| p["name"] == "vbmeta"));

    // GET /api/projects/{name}/partitions/{part}/details
    let details = server
        .get("/api/projects/alpha_rom/partitions/vbmeta/details")
        .await;
    assert_eq!(details.status, 200);
    let det_json = details.json();
    assert_eq!(det_json["name"], "vbmeta");
    assert_eq!(det_json["format"], "vbmeta");

    // DELETE /api/projects/{name}/partitions/{part}
    let del_part = server
        .delete("/api/projects/alpha_rom/partitions/vbmeta")
        .await;
    assert_eq!(del_part.status, 200);
    assert_eq!(del_part.json()["ok"], true);

    // GET /api/projects/{name}/apks
    let apks = server.get("/api/projects/alpha_rom/apks").await;
    assert_eq!(apks.status, 200);
    assert_eq!(apks.json()["backupCount"], 0);

    // POST /api/projects/{name}/rename
    let renamed = server
        .post(
            "/api/projects/alpha_rom/rename",
            json!({ "newName": "gamma_rom" }),
        )
        .await;
    assert_eq!(renamed.status, 200);
    assert_eq!(renamed.json()["project"]["name"], "gamma_rom");

    let list_after_rename = server.get("/api/projects").await;
    assert_eq!(list_after_rename.json()["activeProject"], "gamma_rom");

    // DELETE /api/projects/{name}
    let deleted = server.delete("/api/projects/gamma_rom").await;
    assert_eq!(deleted.status, 200);
    assert_eq!(deleted.json()["ok"], true);

    // Deleted project summary -> 404 Not Found
    let missing = server.get("/api/projects/gamma_rom/summary").await;
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["ok"], false);
}

#[tokio::test]
async fn utilities_endpoints() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    // POST /api/tools/byte-calc
    let bc = server
        .post(
            "/api/tools/byte-calc",
            json!({ "value": "1", "unit": "MiB" }),
        )
        .await;
    assert_eq!(bc.status, 200);
    let bc_json = bc.json();
    assert_eq!(bc_json["bytes"], 1_048_576);
    assert_eq!(bc_json["aligned4k"], 1_048_576);
    assert_eq!(bc_json["aligned1m"], 1_048_576);
    assert_eq!(bc_json["hex"], "0x100000");
    let formatted = bc_json["formatted"].as_array().unwrap();
    assert!(formatted
        .iter()
        .any(|r| r["unit"] == "sectors512" && r["value"] == "2048"));
    assert!(formatted
        .iter()
        .any(|r| r["unit"] == "blocks4k" && r["value"] == "256"));

    let bad_bc = server
        .post(
            "/api/tools/byte-calc",
            json!({ "value": "1", "unit": "bogus" }),
        )
        .await;
    assert_eq!(bad_bc.status, 400);

    // POST /api/tools/selinux-audit
    let avc = r#"
[   12.345] audit: type=1400 avc:  denied  { read } for pid=100 comm="init" scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file permissive=1
[   12.346] audit: type=1400 avc:  denied  { open getattr } for pid=100 comm="init" scontext=u:r:init:s0 tcontext=u:object_r:vendor_file:s0 tclass=file permissive=1
"#;
    let audit = server
        .post("/api/tools/selinux-audit", json!({ "avcLog": avc }))
        .await;
    assert_eq!(audit.status, 200);
    let audit_json = audit.json();
    assert_eq!(audit_json["ruleCount"], 1);
    assert_eq!(
        audit_json["teRules"],
        "allow init vendor_file:file { getattr open read };"
    );
    assert_eq!(
        audit_json["cilRules"],
        "(allow init vendor_file (file (getattr open read)))"
    );

    // POST /api/tools/te2cil
    let te2cil = server
        .post(
            "/api/tools/te2cil",
            json!({ "teText": "allow init vendor_file:file { read open };\n" }),
        )
        .await;
    assert_eq!(te2cil.status, 200);
    assert_eq!(
        te2cil.json()["cilText"],
        "(allow init vendor_file (file (read open)))"
    );

    // POST /api/tools/fstab-edit
    let fstab_path = dir.path().join("fstab.test");
    fs::write(&fstab_path, "system /system ext4 ro wait,avb=vbmeta\n").unwrap();
    let fstab = server
        .post(
            "/api/tools/fstab-edit",
            json!({
                "path": fstab_path.display().to_string(),
                "mode": "strip_avb",
                "dryRun": true
            }),
        )
        .await;
    assert_eq!(fstab.status, 200);
    let fstab_json = fstab.json();
    assert_eq!(fstab_json["changedLines"], 1);
    assert!(fstab_json["preview"]
        .as_str()
        .unwrap()
        .contains("system /system ext4 ro wait"));

    // POST /api/tools/inspect-file
    let inspect = server
        .post(
            "/api/tools/inspect-file",
            json!({ "path": fstab_path.display().to_string() }),
        )
        .await;
    assert_eq!(inspect.status, 200);
    let ins_json = inspect.json();
    assert_eq!(ins_json["fileName"], "fstab.test");
    assert!(ins_json["sha256"].as_str().is_some_and(|s| s.len() == 64));

    // POST /api/tools/mpk-inspect
    let plugin_src = dir.path().join("demo_plugin");
    fs::create_dir_all(&plugin_src).unwrap();
    fs::write(plugin_src.join("info"), b"id=demo\n").unwrap();
    let mpk_path = dir.path().join("demo.mpk");
    ck_oem::pack_mpk(&plugin_src, &mpk_path).unwrap();

    let mpk = server
        .post(
            "/api/tools/mpk-inspect",
            json!({ "path": mpk_path.display().to_string() }),
        )
        .await;
    assert_eq!(mpk.status, 200);
    let entries = mpk.json()["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "info");
    assert!(entries[0]["sizeBytes"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn async_jobs_mcp_and_websocket_events() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    // Connect a real WebSocket client to /ws/events
    let mut ws = TcpStream::connect(server.addr).await.unwrap();
    let handshake = concat!(
        "GET /ws/events HTTP/1.1\r\n",
        "Host: 127.0.0.1\r\n",
        "Upgrade: websocket\r\n",
        "Connection: Upgrade\r\n",
        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
        "Sec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(handshake.as_bytes()).await.unwrap();
    ws.flush().await.unwrap();

    // Read HTTP 101 Switching Protocols response headers
    let mut resp_buf = Vec::new();
    let mut byte = [0u8; 1];
    while !resp_buf.ends_with(b"\r\n\r\n") {
        ws.read_exact(&mut byte).await.unwrap();
        resp_buf.push(byte[0]);
    }
    let resp_str = String::from_utf8_lossy(&resp_buf);
    assert!(
        resp_str.starts_with("HTTP/1.1 101"),
        "unexpected WS upgrade: {resp_str}"
    );

    // Launch an async trim-raw job
    let raw_path = dir.path().join("raw.img");
    let mut raw_data = vec![0u8; 16 * 1024];
    raw_data[0..1000].fill(0x5A);
    fs::write(&raw_path, &raw_data).unwrap();
    let trimmed_path = dir.path().join("trimmed.img");

    let launch = server
        .post(
            "/api/tools/trim-raw",
            json!({
                "inputPath": raw_path.display().to_string(),
                "outputPath": trimmed_path.display().to_string(),
                "alignBytes": 4096
            }),
        )
        .await;
    assert_eq!(launch.status, 200);
    let job_id = launch.json()["jobId"].as_str().unwrap().to_string();
    assert!(!job_id.is_empty());

    // Receive WebSocket frames until we observe job_finished for this jobId
    let mut saw_started = false;
    let mut saw_finished = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !saw_finished && tokio::time::Instant::now() < deadline {
        let frame = tokio::time::timeout(Duration::from_secs(2), read_ws_text_frame(&mut ws))
            .await
            .expect("timed out waiting for WebSocket event");
        let ev: Value = serde_json::from_str(&frame).unwrap();
        if ev["jobId"] == job_id {
            match ev["type"].as_str() {
                Some("job_started") => saw_started = true,
                Some("job_finished") => {
                    assert_eq!(ev["status"], "completed");
                    saw_finished = true;
                }
                _ => {}
            }
        }
    }
    assert!(saw_started, "expected job_started event on /ws/events");
    assert!(saw_finished, "expected job_finished event on /ws/events");
    assert_eq!(fs::metadata(&trimmed_path).unwrap().len(), 4096);

    // GET /api/jobs lists the completed job
    let jobs = server.get("/api/jobs").await;
    assert_eq!(jobs.status, 200);
    let job_list = jobs.json()["jobs"].as_array().unwrap().clone();
    assert!(job_list
        .iter()
        .any(|j| j["jobId"] == job_id && j["status"] == "completed"));

    // POST /api/jobs/{id}/cancel returns 404 for unknown id, 200 for known id
    let cancel_missing = server
        .post("/api/jobs/nonexistent-id/cancel", json!({}))
        .await;
    assert_eq!(cancel_missing.status, 404);
    let cancel_known = server
        .post(&format!("/api/jobs/{job_id}/cancel"), json!({}))
        .await;
    assert_eq!(cancel_known.status, 200);
    assert_eq!(cancel_known.json()["ok"], true);

    // POST /api/mcp (initialize + tools/list + tools/call)
    let init = server
        .post(
            "/api/mcp",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        )
        .await;
    assert_eq!(init.status, 200);
    let init_json = init.json();
    assert_eq!(init_json["jsonrpc"], "2.0");
    assert_eq!(init_json["id"], 1);
    assert_eq!(init_json["result"]["serverInfo"]["name"], "cervine-kitchen");

    let tools_list = server
        .post(
            "/api/mcp",
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        )
        .await;
    assert_eq!(tools_list.status, 200);
    assert!(
        tools_list.json()["result"]["tools"]
            .as_array()
            .unwrap()
            .len()
            >= 5
    );

    let call = server
        .post(
            "/api/mcp",
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "list_projects", "arguments": {} }
            }),
        )
        .await;
    assert_eq!(call.status, 200);
    assert_eq!(call.json()["result"]["isError"], false);
}

#[tokio::test]
async fn static_dir_fallback_and_dev_cors() {
    let dir = tempdir().unwrap();
    let static_dir = dir.path().join("dist");
    fs::create_dir_all(&static_dir).unwrap();
    fs::write(
        static_dir.join("index.html"),
        "<html><body>SPA_INDEX</body></html>",
    )
    .unwrap();
    fs::write(static_dir.join("app.js"), "console.log('ok');").unwrap();

    // Without dev_cors: no Access-Control-Allow-Origin header
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, Some(static_dir.clone()));
    let server = TestServer::start(state, ServerOptions { dev_cors: false }).await;

    let root = server.get("/").await;
    assert_eq!(root.status, 200);
    assert!(root.text().contains("SPA_INDEX"));

    let asset = server.get("/app.js").await;
    assert_eq!(asset.status, 200);
    assert!(asset.text().contains("console.log('ok')"));

    let spa_route = server.get("/projects/demo").await;
    assert_eq!(spa_route.status, 200);
    assert!(spa_route.text().contains("SPA_INDEX"));

    // Unknown /api/* route must still return 404 JSON, never index.html
    let missing_api = server.get("/api/does-not-exist").await;
    assert_eq!(missing_api.status, 404);
    assert_eq!(missing_api.json()["ok"], false);

    let no_cors = server
        .request(
            "GET",
            "/api/health",
            None,
            &[("Origin", "http://localhost:5173")],
        )
        .await;
    assert!(!no_cors.headers.contains_key("access-control-allow-origin"));

    // With dev_cors: permissive CORS header present
    let state_cors = AppState::new(engine, false, None, Some(static_dir));
    let server_cors = TestServer::start(state_cors, ServerOptions { dev_cors: true }).await;
    let with_cors = server_cors
        .request(
            "GET",
            "/api/health",
            None,
            &[("Origin", "http://localhost:5173")],
        )
        .await;
    assert_eq!(
        with_cors
            .headers
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("*")
    );
}

#[tokio::test]
async fn exact_single_entry_partition_inspect_and_delete() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    // Switch to split structure and create a project
    let put_res = server
        .put("/api/settings", json!({ "projectStructure": "split" }))
        .await;
    assert_eq!(put_res.status, 200);

    let created = server
        .post("/api/projects", json!({ "name": "split_demo" }))
        .await;
    assert_eq!(created.status, 200);

    let work_dir = dir.path().join("work").join("split_demo");
    let out_dir = work_dir.join("output");
    let config_dir = work_dir.join("config");
    fs::create_dir_all(work_dir.join("system")).unwrap();
    fs::create_dir_all(&out_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();

    // Distinct payloads: work/system.img (512B), output/system.img (2048B), work/system/dir (1024B)
    let mut work_img = vec![0u8; 512];
    work_img[0..4].copy_from_slice(b"AVB0");
    fs::write(work_dir.join("system.img"), &work_img).unwrap();

    let mut out_img = vec![0u8; 2048];
    out_img[0..4].copy_from_slice(b"AVB0");
    fs::write(out_dir.join("system.img"), &out_img).unwrap();

    fs::write(work_dir.join("system").join("build.prop"), vec![b'x'; 1024]).unwrap();
    fs::write(config_dir.join("system_fs_config"), "/ 0 0 0755\n").unwrap();
    fs::write(
        config_dir.join("system_file_contexts"),
        "/ u:object_r:system_file:s0\n",
    )
    .unwrap();

    // Inspect work/system.img specifically
    let det_work = server
        .get("/api/projects/split_demo/partitions/system.img/details?exact=true&inOutput=false")
        .await;
    assert_eq!(det_work.status, 200);
    assert_eq!(det_work.json()["sizeBytes"], 512);

    // Inspect output/system.img specifically
    let det_out = server
        .get("/api/projects/split_demo/partitions/system.img/details?exact=true&inOutput=true")
        .await;
    assert_eq!(det_out.status, 200);
    assert_eq!(det_out.json()["sizeBytes"], 2048);

    // Inspect unpacked work/system directory specifically
    let det_dir = server
        .get("/api/projects/split_demo/partitions/system/details?exact=true&inOutput=false")
        .await;
    assert_eq!(det_dir.status, 200);
    let det_dir_json = det_dir.json();
    assert_eq!(det_dir_json["sizeBytes"], 1024);
    assert_eq!(det_dir_json["sections"][0]["title"], "Unpacked Directory");

    // Exact delete work/system.img must NOT touch work/system/, output/system.img, or config/*
    let del_work_img = server
        .delete("/api/projects/split_demo/partitions/system.img?exact=true&inOutput=false")
        .await;
    assert_eq!(del_work_img.status, 200);
    assert!(!work_dir.join("system.img").exists());
    assert!(work_dir.join("system").is_dir());
    assert!(out_dir.join("system.img").is_file());
    assert!(config_dir.join("system_fs_config").is_file());
    assert!(config_dir.join("system_file_contexts").is_file());

    // Exact delete output/system.img must NOT touch work/system/ or config/*
    let del_out_img = server
        .delete("/api/projects/split_demo/partitions/system.img?exact=true&inOutput=true")
        .await;
    assert_eq!(del_out_img.status, 200);
    assert!(!out_dir.join("system.img").exists());
    assert!(work_dir.join("system").is_dir());
    assert!(config_dir.join("system_fs_config").is_file());

    // Whole-partition backwards-compatible delete without exact/inOutput removes dir & sidecars
    let del_all = server
        .delete("/api/projects/split_demo/partitions/system")
        .await;
    assert_eq!(del_all.status, 200);
    assert!(!work_dir.join("system").exists());
    assert!(!config_dir.join("system_fs_config").exists());
    assert!(!config_dir.join("system_file_contexts").exists());
}

#[tokio::test]
async fn mcp_notifications_return_204_no_content() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    // JSON-RPC 2.0 notification (no "id") -> 204 No Content with empty body
    let notif = server
        .post(
            "/api/mcp",
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
        )
        .await;
    assert_eq!(notif.status, 204);
    assert!(
        notif.body.is_empty(),
        "expected empty body for 204 notification, got {:?}",
        notif.text()
    );

    // Standard JSON-RPC request (with "id") still returns 200 JSON
    let ping = server
        .post(
            "/api/mcp",
            json!({
                "jsonrpc": "2.0",
                "id": "ping-1",
                "method": "ping"
            }),
        )
        .await;
    assert_eq!(ping.status, 200);
    assert_eq!(ping.json()["id"], "ping-1");
}

#[tokio::test]
async fn mpk_inspect_reports_real_compressed_bytes() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    // Minimal valid deflated ZIP `.mpk` containing `payload.txt` (4096 bytes of 'A', compressed to 22 bytes)
    const ZIP_MPK_BYTES: &[u8] = &[
        80, 75, 3, 4, 20, 0, 0, 0, 8, 0, 3, 123, 148, 93, 64, 52, 166, 254, 22, 0, 0, 0, 0, 16, 0,
        0, 11, 0, 0, 0, 112, 97, 121, 108, 111, 97, 100, 46, 116, 120, 116, 237, 193, 1, 13, 0, 0,
        0, 194, 160, 108, 239, 95, 202, 30, 14, 40, 0, 0, 0, 224, 221, 0, 80, 75, 1, 2, 20, 0, 20,
        0, 0, 0, 8, 0, 3, 123, 148, 93, 64, 52, 166, 254, 22, 0, 0, 0, 0, 16, 0, 0, 11, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 128, 1, 0, 0, 0, 0, 112, 97, 121, 108, 111, 97, 100, 46, 116, 120,
        116, 80, 75, 5, 6, 0, 0, 0, 0, 1, 0, 1, 0, 57, 0, 0, 0, 63, 0, 0, 0, 0, 0,
    ];
    let mpk_path = dir.path().join("compressible.mpk");
    fs::write(&mpk_path, ZIP_MPK_BYTES).unwrap();

    let res = server
        .post(
            "/api/tools/mpk-inspect",
            json!({ "path": mpk_path.display().to_string() }),
        )
        .await;
    assert_eq!(res.status, 200);
    let entries = res.json()["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "payload.txt");
    assert_eq!(entries[0]["sizeBytes"], 4096);
    assert_eq!(entries[0]["compressedBytes"], 22);
}

#[tokio::test]
async fn trim_raw_preserves_zero_and_one_align_bytes() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    let raw_path = dir.path().join("unaligned.img");
    let mut raw_data = vec![0u8; 16 * 1024];
    raw_data[0..1000].fill(0x5A);
    fs::write(&raw_path, &raw_data).unwrap();

    for (name, payload, expected_len) in [
        ("zero", json!({ "alignBytes": 0 }), 1000u64),
        ("one", json!({ "alignBytes": 1 }), 1000u64),
        ("default", json!({}), 4096u64),
    ] {
        let out_path = dir.path().join(format!("trimmed_{name}.img"));
        let mut body = payload;
        body["inputPath"] = json!(raw_path.display().to_string());
        body["outputPath"] = json!(out_path.display().to_string());

        let launch = server.post("/api/tools/trim-raw", body).await;
        assert_eq!(launch.status, 200);
        let job_id = launch.json()["jobId"].as_str().unwrap().to_string();

        // Wait for job completion via /api/jobs
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let jobs = server.get("/api/jobs").await;
            assert_eq!(jobs.status, 200);
            let done = jobs.json()["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["jobId"] == job_id)
                .and_then(|j| j["status"].as_str())
                .is_some_and(|s| s == "completed");
            if done {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for trim-raw ({name})"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        assert_eq!(
            fs::metadata(&out_path).unwrap().len(),
            expected_len,
            "unexpected trimmed length for case {name}"
        );
    }
}

#[tokio::test]
async fn websocket_lag_emits_resync_event() {
    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let state = AppState::new(Arc::clone(&engine), false, None, None);
    let server = TestServer::start(state, ServerOptions::default()).await;

    let mut ws = TcpStream::connect(server.addr).await.unwrap();
    let handshake = concat!(
        "GET /ws/events HTTP/1.1\r\n",
        "Host: 127.0.0.1\r\n",
        "Upgrade: websocket\r\n",
        "Connection: Upgrade\r\n",
        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
        "Sec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(handshake.as_bytes()).await.unwrap();
    ws.flush().await.unwrap();

    let mut resp_buf = Vec::new();
    let mut byte = [0u8; 1];
    while !resp_buf.ends_with(b"\r\n\r\n") {
        ws.read_exact(&mut byte).await.unwrap();
        resp_buf.push(byte[0]);
    }
    assert!(String::from_utf8_lossy(&resp_buf).starts_with("HTTP/1.1 101"));

    // Wait until the WS handler has subscribed by receiving one probe event
    let probe_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        engine
            .jobs()
            .emit_workspace_changed(Some("ws_probe".to_string()));
        if let Ok(frame) =
            tokio::time::timeout(Duration::from_millis(100), read_ws_text_frame(&mut ws)).await
        {
            let ev: Value = serde_json::from_str(&frame).unwrap();
            if ev["type"] == "workspace_changed" && ev["project"] == "ws_probe" {
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < probe_deadline,
            "timed out waiting for WS probe event"
        );
    }

    // Burst more than EVENT_BUS_CAPACITY (512) synchronously without yielding to force RecvError::Lagged
    for i in 0..1024usize {
        engine
            .jobs()
            .emit_workspace_changed(Some(format!("burst_{i}")));
    }

    let mut saw_resync = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !saw_resync && tokio::time::Instant::now() < deadline {
        let frame = tokio::time::timeout(Duration::from_secs(2), read_ws_text_frame(&mut ws))
            .await
            .expect("timed out waiting for resync frame");
        let ev: Value = serde_json::from_str(&frame).unwrap();
        if ev["type"] == "resync" {
            assert!(
                ev["skipped"].as_u64().unwrap_or(0) > 0,
                "expected skipped > 0 in resync event: {ev}"
            );
            saw_resync = true;
        }
    }
    assert!(
        saw_resync,
        "expected WebSocket resync event after lag burst"
    );
}

#[tokio::test]
async fn updater_check_download_verify_and_reject_corrupt_sha256() {
    use axum::routing::get;
    use axum::Router;
    use ck_desktop::UpdateManager;
    use sha2::{Digest, Sha256};

    let payload = b"synthetic-cervine-kitchen-release-payload".to_vec();
    let payload_sha = hex::encode(Sha256::digest(&payload));
    let payload_len = payload.len() as u64;

    let good_index = json!({
        "schema": "cervine.tools-index/1",
        "digest_sha256": "551d90093dc3f0b28f82f0a53b4127003f1fb64e5901c602d99d3bb973ef6e31",
        "tools": {
            "cervine-kitchen-windows": {
                "tool_id": "cervine-kitchen-windows",
                "version": "9.9.9",
                "version_code": 90909,
                "file_name": "cervine-kitchen-test.zip",
                "file_bytes": payload_len,
                "file_sha256": payload_sha,
                "download_path": "/tools/cervine-kitchen-windows",
                "release_notes": "修复分层目录与卡刷包封装逻辑",
                "published_at_utc": "2026-12-20T09:30:00Z"
            },
            "cervine-kitchen-bad": {
                "tool_id": "cervine-kitchen-bad",
                "version": "9.9.9",
                "file_name": "bad.zip",
                "file_bytes": payload_len,
                "file_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
                "download_path": "/tools/cervine-kitchen-bad"
            }
        }
    });

    let index_clone = good_index.clone();
    let body_good = payload.clone();
    let body_bad = payload.clone();
    let mock_router = Router::new()
        .route(
            "/tools-index-v1.json",
            get(move || {
                let v = index_clone.clone();
                async move { axum::Json(v) }
            }),
        )
        .route(
            "/tools/cervine-kitchen-windows",
            get(move || {
                let b = body_good.clone();
                async move { b }
            }),
        )
        .route(
            "/tools/cervine-kitchen-bad",
            get(move || {
                let b = body_bad.clone();
                async move { b }
            }),
        );

    let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let (_mock_tx, mock_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_router)
            .with_graceful_shutdown(async {
                let _ = mock_rx.await;
            })
            .await;
    });

    let dir = tempdir().unwrap();
    let engine = new_test_engine(dir.path().to_path_buf());
    let index_url = format!("http://{mock_addr}/tools-index-v1.json");
    let updater = Arc::new(UpdateManager::with_config(
        index_url.clone(),
        Some("cervine-kitchen-windows".to_string()),
        "0.3.1".to_string(),
        dir.path().join("updates"),
    ));
    let state = AppState::with_updater(Arc::clone(&engine), false, None, None, updater);
    let server = TestServer::start(state, ServerOptions::default()).await;

    let st0 = server.get("/api/update/status").await;
    assert_eq!(st0.status, 200);
    assert_eq!(st0.json()["status"], "idle");

    let checked = server.post("/api/update/check", json!({})).await;
    assert_eq!(checked.status, 200);
    let checked_json = checked.json();
    assert_eq!(checked_json["status"], "available");
    assert_eq!(checked_json["latestVersion"], "9.9.9");
    assert_eq!(checked_json["releaseNotes"], "修复分层目录与卡刷包封装逻辑");

    let dl = server.post("/api/update/download", json!({})).await;
    assert_eq!(dl.status, 200);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let st = server.get("/api/update/status").await.json();
        if st["status"] == "ready" {
            let p = PathBuf::from(st["downloadedPath"].as_str().unwrap());
            assert_eq!(fs::read(&p).unwrap(), payload);
            break;
        }
        assert_ne!(st["status"], "error", "unexpected download error: {st}");
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for update download: {st}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    // Corrupt SHA-256 must fail verification and never produce a ready file
    let bad_updater = Arc::new(UpdateManager::with_config(
        index_url,
        Some("cervine-kitchen-bad".to_string()),
        "0.3.1".to_string(),
        dir.path().join("updates-bad"),
    ));
    let bad_state = AppState::with_updater(engine, false, None, None, bad_updater);
    let bad_server = TestServer::start(bad_state, ServerOptions::default()).await;
    assert_eq!(
        bad_server.post("/api/update/check", json!({})).await.status,
        200
    );
    assert_eq!(
        bad_server
            .post("/api/update/download", json!({}))
            .await
            .status,
        200
    );
    let bad_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let st = bad_server.get("/api/update/status").await.json();
        if st["status"] == "error" {
            assert!(st["error"].as_str().unwrap().contains("SHA-256"));
            assert!(!dir.path().join("updates-bad/bad.zip").exists());
            break;
        }
        assert_ne!(st["status"], "ready");
        assert!(
            tokio::time::Instant::now() < bad_deadline,
            "timed out waiting for bad SHA error: {st}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}
