//! Axum 0.8 HTTP + WebSocket API server implementing `docs/API_CONTRACT.md`,
//! plus static UI asset serving (optional `embed-ui` or runtime `ServeDir` fallback).

use crate::updater::{ApplyUpdateResult, UpdateManager, UpdateStateSnapshot};
use crate::window::{WindowCommand, WindowController};
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequest, FromRequestParts, Path as AxumPath, Query, Request, State};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use ck_common::{CkError, NoopSink, ProgressSink};
use ck_engine::{
    project_work_dir, validate_project_name, ApkItem, ConvertRequest, FileInspectResult,
    ImportRequest, JobInfo, KitchenEngine, KitchenSettings, PackRequest, PackSuperRequest,
    PackZipRequest, PartitionDetails, PartitionEntry, PatchMetadataRequest, ProjectDetailSummary,
    ProjectSummary, SettingsPatch, UnpackRequest,
};
use ck_oem::{
    avc_log_to_rules, calculate_bytes, edit_fstab_file, inspect_mpk, te_to_cil, trim_raw_image,
    ByteCalcResult, FstabEditMode, ToolStatus,
};
use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};

const AUTO_SHA256_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Configuration options for [`build_router`].
#[derive(Debug, Clone, Default)]
pub struct ServerOptions {
    /// Enable permissive CORS headers (for Vite dev server during local development).
    pub dev_cors: bool,
}

/// Shared application state injected into all Axum route handlers.
#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<KitchenEngine>,
    pub frameless: bool,
    pub window: Option<WindowController>,
    pub static_dir: Option<PathBuf>,
    pub updater: Arc<UpdateManager>,
}

impl AppState {
    pub fn new(
        engine: Arc<KitchenEngine>,
        frameless: bool,
        window: Option<WindowController>,
        static_dir: Option<PathBuf>,
    ) -> Self {
        Self::with_updater(
            engine,
            frameless,
            window,
            static_dir,
            Arc::new(UpdateManager::new()),
        )
    }

    pub fn with_updater(
        engine: Arc<KitchenEngine>,
        frameless: bool,
        window: Option<WindowController>,
        static_dir: Option<PathBuf>,
        updater: Arc<UpdateManager>,
    ) -> Self {
        Self {
            engine,
            frameless,
            window,
            static_dir,
            updater,
        }
    }
}

/// Resolves the runtime frontend assets directory using the standard lookup order:
/// 1. Explicit `--static-dir` override (if provided and exists)
/// 2. Executable sibling `frontend/dist`
/// 3. Executable sibling `web`
/// 4. Current working directory `frontend/dist`
/// 5. Workspace `frontend/dist` relative to `CARGO_MANIFEST_DIR`
pub fn resolve_static_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        return None;
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("frontend").join("dist"));
            candidates.push(exe_dir.join("web"));
            candidates.push(exe_dir.join("..").join("Resources").join("web"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("frontend").join("dist"));
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("frontend")
            .join("dist"),
    );

    candidates.into_iter().find(|p| p.is_dir())
}

// ============================================================================
// Structured Error & JSON Extractor
// ============================================================================

#[derive(Debug, Serialize)]
struct ErrorBody {
    ok: bool,
    error: String,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
        }
    }
}

impl From<CkError> for ApiError {
    fn from(err: CkError) -> Self {
        let status = match &err {
            CkError::NotFound(_) => StatusCode::NOT_FOUND,
            CkError::InvalidArgument(msg) => {
                if msg.to_ascii_lowercase().contains("already exists") {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::BAD_REQUEST
                }
            }
            CkError::InvalidPath(_)
            | CkError::InvalidFormat { .. }
            | CkError::Unsupported(_)
            | CkError::Integrity(_)
            | CkError::Serde(_) => StatusCode::BAD_REQUEST,
            CkError::Canceled => StatusCode::CONFLICT,
            CkError::Io(io_err) => match io_err.kind() {
                ErrorKind::NotFound => StatusCode::NOT_FOUND,
                ErrorKind::AlreadyExists => StatusCode::CONFLICT,
                ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            CkError::ExternalTool { .. } | CkError::Other(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self {
            status,
            message: err.to_string(),
        }
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rej: JsonRejection) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: rej.body_text(),
        }
    }
}

impl From<QueryRejection> for ApiError {
    fn from(rej: QueryRejection) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: rej.body_text(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                ok: false,
                error: self.message,
            }),
        )
            .into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

/// Custom JSON extractor returning structured `{ "ok": false, "error": "..." }` on rejection.
struct ApiJson<T>(T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(req, state).await?;
        Ok(Self(value))
    }
}

/// Custom query extractor returning structured `{ "ok": false, "error": "..." }` on rejection.
struct ApiQuery<T>(T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Query(value) = Query::<T>::from_request_parts(parts, state).await?;
        Ok(Self(value))
    }
}

async fn run_blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("background worker failed: {e}")))?
}

fn ensure_project_exists(engine: &KitchenEngine, name: &str) -> Result<String, ApiError> {
    let valid = validate_project_name(name)?;
    let settings = engine.settings();
    let dir = project_work_dir(&settings, &valid)?;
    if !dir.is_dir() {
        return Err(ApiError::not_found(format!("project '{valid}' not found")));
    }
    Ok(valid)
}

// ============================================================================
// Request & Response DTOs (`docs/API_CONTRACT.md`)
// ============================================================================

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OkResponse {
    ok: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    platform: &'static str,
    arch: &'static str,
    frameless: bool,
    work_root: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowActionRequest {
    action: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogFilter {
    name: String,
    extensions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogPickRequest {
    kind: String,
    title: Option<String>,
    filters: Option<Vec<DialogFilter>>,
    default_name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DialogPickResponse {
    ok: bool,
    paths: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenPathRequest {
    path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolchainsResponse {
    tools: Vec<ToolStatus>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectsListResponse {
    active_project: Option<String>,
    projects: Vec<ProjectSummary>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectNameRequest {
    name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectResponse {
    project: ProjectSummary,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectProjectResponse {
    active_project: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenameProjectRequest {
    new_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PartitionsResponse {
    partitions: Vec<PartitionEntry>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PartitionEntryQuery {
    #[serde(alias = "in_output")]
    in_output: Option<bool>,
    exact: Option<bool>,
    stage: Option<String>,
}

impl PartitionEntryQuery {
    fn use_exact(&self) -> bool {
        self.exact.unwrap_or(false)
            || self.in_output.is_some()
            || self.stage.as_deref().is_some_and(|s| !s.trim().is_empty())
    }

    fn target_spec(&self, part: &str) -> String {
        if let Some(stage) = self
            .stage
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !part.contains('/') {
                return format!("{stage}/{part}");
            }
        }
        part.to_string()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobHandleResponse {
    job_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApksListResponse {
    apks: Vec<ApkItem>,
    backup_count: usize,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveApksRequest {
    rel_paths: Vec<String>,
    #[serde(default = "default_true")]
    backup: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoveApksResponse {
    removed: usize,
    backup_count: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RestoreApksRequest {
    rel_paths: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoreApksResponse {
    restored: usize,
    backup_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectFileRequest {
    path: String,
    sha256: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ByteCalcRequest {
    value: String,
    unit: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ByteFormattedRow {
    unit: String,
    value: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ByteCalcResponse {
    bytes: u64,
    aligned4k: u64,
    aligned1m: u64,
    hex: String,
    formatted: Vec<ByteFormattedRow>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeSparseRequest {
    input_paths: Vec<String>,
    output_path: String,
    #[serde(default)]
    delete_source: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrimRawRequest {
    input_path: String,
    output_path: Option<String>,
    align_bytes: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FstabEditRequest {
    path: String,
    mode: FstabEditMode,
    #[serde(default = "default_true")]
    dry_run: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FstabEditResponse {
    changed_lines: usize,
    preview: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelinuxAuditRequest {
    avc_log: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SelinuxAuditResponse {
    te_rules: String,
    cil_rules: String,
    rule_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Te2CilRequest {
    te_text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Te2CilResponse {
    cil_text: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MpkInspectRequest {
    path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MpkInspectEntry {
    name: String,
    size_bytes: u64,
    compressed_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MpkInspectResponse {
    entries: Vec<MpkInspectEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobsListResponse {
    jobs: Vec<JobInfo>,
}

#[derive(Debug, Serialize)]
struct WsResyncEvent {
    #[serde(rename = "type")]
    kind: &'static str,
    skipped: u64,
}

// ============================================================================
// Router Construction
// ============================================================================

/// Builds the full Cervine Kitchen HTTP + WebSocket router with optional static frontend serving.
pub fn build_router(state: AppState, options: ServerOptions) -> Router {
    let static_dir = state.static_dir.clone();

    let mut router = Router::new()
        // 1. System & Window Controls
        .route("/api/health", get(health))
        .route("/api/window/action", post(window_action))
        .route("/api/dialog/pick", post(dialog_pick))
        .route("/api/shell/open-path", post(shell_open_path))
        // 1b. In-App Auto-Updater
        .route("/api/update/status", get(update_status))
        .route("/api/update/check", post(update_check))
        .route("/api/update/download", post(update_download))
        .route("/api/update/cancel", post(update_cancel))
        .route("/api/update/apply", post(update_apply))
        // 2. Settings & Toolchain
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/toolchains", get(list_toolchains))
        // 3. Projects & Workspace Overview
        .route("/api/projects", get(list_projects).post(create_project))
        .route("/api/projects/select", post(select_project))
        .route("/api/projects/{name}/rename", post(rename_project))
        .route("/api/projects/{name}", delete(delete_project))
        .route("/api/projects/{name}/summary", get(project_summary))
        .route("/api/projects/{name}/partitions", get(list_partitions))
        .route(
            "/api/projects/{name}/partitions/{part}/details",
            get(partition_details),
        )
        .route(
            "/api/projects/{name}/partitions/{part}",
            delete(delete_partition),
        )
        // 4. ROM / Partition Operations (Async Jobs)
        .route("/api/projects/{name}/import", post(start_import))
        .route("/api/projects/{name}/unpack", post(start_unpack))
        .route("/api/projects/{name}/pack", post(start_pack))
        .route("/api/projects/{name}/convert", post(start_convert))
        .route("/api/projects/{name}/pack-super", post(start_pack_super))
        .route("/api/projects/{name}/pack-zip", post(start_pack_zip))
        .route(
            "/api/projects/{name}/patch-metadata",
            post(start_patch_metadata),
        )
        // 5. APK Manager
        .route("/api/projects/{name}/apks", get(list_apks))
        .route("/api/projects/{name}/apks/remove", post(remove_apks))
        .route("/api/projects/{name}/apks/restore", post(restore_apks))
        // 6. Standalone Utilities Workbench
        .route("/api/tools/inspect-file", post(tool_inspect_file))
        .route("/api/tools/byte-calc", post(tool_byte_calc))
        .route("/api/tools/merge-sparse", post(tool_merge_sparse))
        .route("/api/tools/trim-raw", post(tool_trim_raw))
        .route("/api/tools/fstab-edit", post(tool_fstab_edit))
        .route("/api/tools/selinux-audit", post(tool_selinux_audit))
        .route("/api/tools/te2cil", post(tool_te2cil))
        .route("/api/tools/mpk-inspect", post(tool_mpk_inspect))
        // 7. Jobs, MCP & Real-Time Event Stream
        .route("/api/jobs", get(list_jobs))
        .route("/api/jobs/{id}/cancel", post(cancel_job))
        .route("/api/mcp", post(handle_mcp))
        .route("/ws/events", get(ws_events))
        // Guard unknown /api/* paths so they never fall through to SPA index.html
        .route("/api/{*rest}", any(api_not_found))
        .with_state(state);

    router = attach_static_fallback(router, static_dir);

    if options.dev_cors {
        router = router.layer(CorsLayer::permissive());
    }

    router
}

fn attach_static_fallback(router: Router, static_dir: Option<PathBuf>) -> Router {
    if let Some(dir) = static_dir {
        if dir.is_dir() {
            let index = dir.join("index.html");
            if index.is_file() {
                return router.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)));
            }
            return router.fallback_service(ServeDir::new(dir));
        }
    }

    #[cfg(feature = "embed-ui")]
    {
        return router.fallback(serve_embedded_asset);
    }

    #[cfg(not(feature = "embed-ui"))]
    {
        router.fallback(serve_missing_ui_fallback)
    }
}

#[cfg(feature = "embed-ui")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../frontend/dist"]
struct EmbeddedAssets;

#[cfg(feature = "embed-ui")]
async fn serve_embedded_asset(uri: axum::http::Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    if raw.starts_with("api/") || raw.starts_with("ws/") {
        return ApiError::not_found("endpoint not found").into_response();
    }

    let lookup = if raw.is_empty() { "index.html" } else { raw };
    let (resolved_path, asset) = match EmbeddedAssets::get(lookup) {
        Some(file) => (lookup, file),
        None => match EmbeddedAssets::get("index.html") {
            Some(index) => ("index.html", index),
            None => return serve_missing_ui_fallback().await.into_response(),
        },
    };

    let mime = mime_guess::from_path(resolved_path).first_or_octet_stream();
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, mime.as_ref())],
        asset.data.into_owned(),
    )
        .into_response()
}

async fn serve_missing_ui_fallback() -> impl IntoResponse {
    (
        StatusCode::OK,
        Html(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Cervine Kitchen</title></head>\
             <body style=\"font-family:system-ui,sans-serif;padding:2rem;background:#0f172a;color:#e2e8f0\">\
             <h1>Cervine Kitchen API Server</h1>\
             <p>Backend is running. Build <code>frontend/dist</code> or pass <code>--static-dir</code> to serve the web UI.</p>\
             </body></html>",
        ),
    )
}

async fn api_not_found() -> ApiError {
    ApiError::not_found("API endpoint not found")
}

// ============================================================================
// 1. System & Window Controls Handlers
// ============================================================================

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let work_root = state.engine.settings().work_root;
    Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        frameless: state.frameless,
        work_root,
    })
}

async fn window_action(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<WindowActionRequest>,
) -> ApiResult<OkResponse> {
    let cmd = match req.action.trim().to_ascii_lowercase().as_str() {
        "minimize" => WindowCommand::Minimize,
        "maximize" => WindowCommand::MaximizeToggle,
        "close" => WindowCommand::Close,
        "drag" => WindowCommand::DragWindow,
        other => {
            return Err(ApiError::bad_request(format!(
                "unsupported window action '{other}' (expected minimize, maximize, close, or drag)"
            )));
        }
    };

    if let Some(controller) = &state.window {
        controller.send(cmd).map_err(ApiError::internal)?;
    }

    Ok(Json(OkResponse { ok: true }))
}

async fn dialog_pick(ApiJson(req): ApiJson<DialogPickRequest>) -> ApiResult<DialogPickResponse> {
    let kind = req.kind.trim().to_ascii_lowercase();
    if !matches!(kind.as_str(), "file" | "files" | "folder" | "save") {
        return Err(ApiError::bad_request(format!(
            "unsupported dialog kind '{kind}' (expected file, files, folder, or save)"
        )));
    }

    let paths = run_blocking(move || {
        let mut dialog = rfd::FileDialog::new();
        if let Some(title) = req.title.as_deref().filter(|s| !s.trim().is_empty()) {
            dialog = dialog.set_title(title);
        }
        if let Some(default_name) = req.default_name.as_deref().filter(|s| !s.trim().is_empty()) {
            dialog = dialog.set_file_name(default_name);
        }
        if let Some(filters) = req.filters {
            for f in filters {
                let cleaned: Vec<String> = f
                    .extensions
                    .iter()
                    .map(|e| e.trim().trim_start_matches('.').to_string())
                    .filter(|e| !e.is_empty())
                    .collect();
                if !cleaned.is_empty() {
                    let refs: Vec<&str> = cleaned.iter().map(String::as_str).collect();
                    dialog = dialog.add_filter(&f.name, &refs);
                }
            }
        }

        let picked: Vec<PathBuf> = match kind.as_str() {
            "file" => dialog.pick_file().into_iter().collect(),
            "files" => dialog.pick_files().unwrap_or_default(),
            "folder" => dialog.pick_folder().into_iter().collect(),
            "save" => dialog.save_file().into_iter().collect(),
            _ => Vec::new(),
        };

        Ok(picked
            .into_iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<String>>())
    })
    .await?;

    Ok(Json(DialogPickResponse { ok: true, paths }))
}

async fn shell_open_path(ApiJson(req): ApiJson<OpenPathRequest>) -> ApiResult<OkResponse> {
    let trimmed = req.path.trim().to_string();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("path cannot be empty"));
    }

    run_blocking(move || {
        let target = PathBuf::from(&trimmed);
        if !target.exists() {
            return Err(ApiError::not_found(format!(
                "path does not exist: {}",
                target.display()
            )));
        }
        open::that(&target).map_err(|e| ApiError::internal(format!("failed to open path: {e}")))?;
        Ok(())
    })
    .await?;

    Ok(Json(OkResponse { ok: true }))
}

// ============================================================================
// 2. Settings & Toolchain Handlers
// ============================================================================

async fn get_settings(State(state): State<AppState>) -> Json<KitchenSettings> {
    Json(state.engine.settings())
}

async fn put_settings(
    State(state): State<AppState>,
    ApiJson(patch): ApiJson<SettingsPatch>,
) -> ApiResult<KitchenSettings> {
    let engine = Arc::clone(&state.engine);
    let updated =
        run_blocking(move || engine.update_settings(patch).map_err(ApiError::from)).await?;
    Ok(Json(updated))
}

async fn list_toolchains(State(state): State<AppState>) -> ApiResult<ToolchainsResponse> {
    let engine = Arc::clone(&state.engine);
    let tools = run_blocking(move || Ok(engine.list_toolchains())).await?;
    Ok(Json(ToolchainsResponse { tools }))
}

// ============================================================================
// 3. Projects & Workspace Overview Handlers
// ============================================================================

async fn list_projects(State(state): State<AppState>) -> ApiResult<ProjectsListResponse> {
    let engine = Arc::clone(&state.engine);
    let (active_project, projects) = run_blocking(move || {
        let active = engine.settings().active_project;
        let list = engine.list_projects()?;
        Ok((active, list))
    })
    .await?;
    Ok(Json(ProjectsListResponse {
        active_project,
        projects,
    }))
}

async fn create_project(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<ProjectNameRequest>,
) -> ApiResult<ProjectResponse> {
    let engine = Arc::clone(&state.engine);
    let project =
        run_blocking(move || engine.create_project(&req.name).map_err(ApiError::from)).await?;
    Ok(Json(ProjectResponse { project }))
}

async fn select_project(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<ProjectNameRequest>,
) -> ApiResult<SelectProjectResponse> {
    let engine = Arc::clone(&state.engine);
    let active_project =
        run_blocking(move || engine.select_project(&req.name).map_err(ApiError::from)).await?;
    Ok(Json(SelectProjectResponse { active_project }))
}

async fn rename_project(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<RenameProjectRequest>,
) -> ApiResult<ProjectResponse> {
    let engine = Arc::clone(&state.engine);
    let project = run_blocking(move || {
        engine
            .rename_project(&name, &req.new_name)
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(ProjectResponse { project }))
}

async fn delete_project(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> ApiResult<OkResponse> {
    let engine = Arc::clone(&state.engine);
    run_blocking(move || engine.delete_project(&name).map_err(ApiError::from)).await?;
    Ok(Json(OkResponse { ok: true }))
}

async fn project_summary(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> ApiResult<ProjectDetailSummary> {
    let engine = Arc::clone(&state.engine);
    let summary =
        run_blocking(move || engine.project_summary(&name).map_err(ApiError::from)).await?;
    Ok(Json(summary))
}

async fn list_partitions(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> ApiResult<PartitionsResponse> {
    let engine = Arc::clone(&state.engine);
    let partitions =
        run_blocking(move || engine.scan_partitions(&name).map_err(ApiError::from)).await?;
    Ok(Json(PartitionsResponse { partitions }))
}

async fn partition_details(
    State(state): State<AppState>,
    AxumPath((name, part)): AxumPath<(String, String)>,
    ApiQuery(query): ApiQuery<PartitionEntryQuery>,
) -> ApiResult<PartitionDetails> {
    let engine = Arc::clone(&state.engine);
    let details = run_blocking(move || {
        if query.use_exact() {
            let spec = query.target_spec(&part);
            engine.inspect_partition_entry_details(&name, &spec, query.in_output)
        } else {
            engine.inspect_partition_details(&name, &part)
        }
        .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(details))
}

async fn delete_partition(
    State(state): State<AppState>,
    AxumPath((name, part)): AxumPath<(String, String)>,
    ApiQuery(query): ApiQuery<PartitionEntryQuery>,
) -> ApiResult<OkResponse> {
    let engine = Arc::clone(&state.engine);
    run_blocking(move || {
        if query.use_exact() {
            let spec = query.target_spec(&part);
            engine.delete_partition_entry(&name, &spec, query.in_output)
        } else {
            engine.delete_partition(&name, &part)
        }
        .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(OkResponse { ok: true }))
}

// ============================================================================
// 4. ROM / Partition Operations (Async Jobs)
// ============================================================================

async fn start_import(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<ImportRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    if req.source_path.trim().is_empty() {
        return Err(ApiError::bad_request("sourcePath cannot be empty"));
    }
    let job_id = state.engine.start_import(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

async fn start_unpack(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<UnpackRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    let job_id = state.engine.start_unpack(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

async fn start_pack(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<PackRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    let job_id = state.engine.start_pack(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

async fn start_convert(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<ConvertRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    let job_id = state.engine.start_convert(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

async fn start_pack_super(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<PackSuperRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    let job_id = state.engine.start_pack_super(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

async fn start_pack_zip(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<PackZipRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    let job_id = state.engine.start_pack_zip(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

async fn start_patch_metadata(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<PatchMetadataRequest>,
) -> ApiResult<JobHandleResponse> {
    let project = ensure_project_exists(&state.engine, &name)?;
    let job_id = state.engine.start_patch_metadata(project, req);
    Ok(Json(JobHandleResponse { job_id }))
}

// ============================================================================
// 5. APK Manager Handlers
// ============================================================================

async fn list_apks(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> ApiResult<ApksListResponse> {
    let engine = Arc::clone(&state.engine);
    let (apks, backup_count) = run_blocking(move || {
        let sink = NoopSink::new();
        let apks = engine.scan_apks(&name, &sink)?;
        let backup_count = engine.backup_count(&name)?;
        Ok((apks, backup_count))
    })
    .await?;
    Ok(Json(ApksListResponse { apks, backup_count }))
}

async fn remove_apks(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<RemoveApksRequest>,
) -> ApiResult<RemoveApksResponse> {
    let engine = Arc::clone(&state.engine);
    let (removed, backup_count) = run_blocking(move || {
        engine
            .remove_apks(&name, &req.rel_paths, req.backup)
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(RemoveApksResponse {
        removed,
        backup_count,
    }))
}

async fn restore_apks(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    ApiJson(req): ApiJson<RestoreApksRequest>,
) -> ApiResult<RestoreApksResponse> {
    let engine = Arc::clone(&state.engine);
    let (restored, backup_count) = run_blocking(move || {
        engine
            .restore_apks(&name, req.rel_paths.as_deref())
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(RestoreApksResponse {
        restored,
        backup_count,
    }))
}

// ============================================================================
// 6. Standalone Utilities Workbench Handlers
// ============================================================================

async fn tool_inspect_file(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<InspectFileRequest>,
) -> ApiResult<FileInspectResult> {
    let trimmed = req.path.trim().to_string();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("path cannot be empty"));
    }
    let engine = Arc::clone(&state.engine);
    let sha_opt = req.sha256;
    let res = run_blocking(move || {
        let path = PathBuf::from(&trimmed);
        let compute_sha256 = sha_opt.unwrap_or_else(|| {
            std::fs::metadata(&path)
                .map(|m| m.is_file() && m.len() <= AUTO_SHA256_MAX_BYTES)
                .unwrap_or(false)
        });
        engine
            .inspect_file(&path, compute_sha256)
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

fn format_byte_calc_rows(res: &ByteCalcResult) -> Vec<ByteFormattedRow> {
    let b = res.bytes as f64;
    let fmt = |v: f64| -> String {
        if (v - v.round()).abs() < 1e-9 {
            format!("{}", v.round() as u64)
        } else {
            let s = format!("{v:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    };
    vec![
        ByteFormattedRow {
            unit: "B".to_string(),
            value: res.bytes.to_string(),
        },
        ByteFormattedRow {
            unit: "KB".to_string(),
            value: fmt(b / 1_000.0),
        },
        ByteFormattedRow {
            unit: "MB".to_string(),
            value: fmt(b / 1_000_000.0),
        },
        ByteFormattedRow {
            unit: "GB".to_string(),
            value: fmt(b / 1_000_000_000.0),
        },
        ByteFormattedRow {
            unit: "KiB".to_string(),
            value: fmt(b / 1024.0),
        },
        ByteFormattedRow {
            unit: "MiB".to_string(),
            value: fmt(b / (1024.0 * 1024.0)),
        },
        ByteFormattedRow {
            unit: "GiB".to_string(),
            value: fmt(b / (1024.0 * 1024.0 * 1024.0)),
        },
        ByteFormattedRow {
            unit: "sectors512".to_string(),
            value: res.sectors512.to_string(),
        },
        ByteFormattedRow {
            unit: "blocks4k".to_string(),
            value: res.blocks4k.to_string(),
        },
    ]
}

async fn tool_byte_calc(ApiJson(req): ApiJson<ByteCalcRequest>) -> ApiResult<ByteCalcResponse> {
    let res = calculate_bytes(&req.value, &req.unit)?;
    let formatted = format_byte_calc_rows(&res);
    Ok(Json(ByteCalcResponse {
        bytes: res.bytes,
        aligned4k: res.aligned4k,
        aligned1m: res.aligned1m,
        hex: res.hex,
        formatted,
    }))
}

async fn tool_merge_sparse(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<MergeSparseRequest>,
) -> ApiResult<JobHandleResponse> {
    if req.input_paths.is_empty() {
        return Err(ApiError::bad_request("inputPaths cannot be empty"));
    }
    if req.output_path.trim().is_empty() {
        return Err(ApiError::bad_request("outputPath cannot be empty"));
    }

    let inputs: Vec<PathBuf> = req
        .input_paths
        .iter()
        .map(|s| PathBuf::from(s.trim()))
        .collect();
    let output = PathBuf::from(req.output_path.trim());
    let delete_source = req.delete_source;

    let job_id = state
        .engine
        .jobs()
        .spawn_blocking_job("Merge sparse images", None, move |sink| {
            sink.info(&format!(
                "Merging {} sparse segment(s) -> {}",
                inputs.len(),
                output.display()
            ));
            let merged_bytes = ck_storage::merge_sparse_images(&inputs, &output, sink)?;
            sink.info(&format!("Merged raw output size: {merged_bytes} bytes"));

            if delete_source {
                let out_canon = output.canonicalize().ok();
                for src in &inputs {
                    let same = match (&out_canon, src.canonicalize().ok()) {
                        (Some(o), Some(s)) => *o == s,
                        _ => src == &output,
                    };
                    if !same && src.is_file() {
                        let _ = std::fs::remove_file(src);
                    }
                }
            }
            Ok(())
        });

    Ok(Json(JobHandleResponse { job_id }))
}

async fn tool_trim_raw(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<TrimRawRequest>,
) -> ApiResult<JobHandleResponse> {
    let input_str = req.input_path.trim().to_string();
    if input_str.is_empty() {
        return Err(ApiError::bad_request("inputPath cannot be empty"));
    }

    let input = PathBuf::from(input_str);
    let output = req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let align_bytes = req.align_bytes.unwrap_or(4096);

    let job_id = state
        .engine
        .jobs()
        .spawn_blocking_job("Trim raw image", None, move |sink| {
            let (old_sz, new_sz) = trim_raw_image(&input, output.as_deref(), align_bytes, sink)?;
            sink.info(&format!(
                "Trimmed raw image: {old_sz} -> {new_sz} bytes (align={align_bytes})"
            ));
            Ok(())
        });

    Ok(Json(JobHandleResponse { job_id }))
}

async fn tool_fstab_edit(ApiJson(req): ApiJson<FstabEditRequest>) -> ApiResult<FstabEditResponse> {
    let trimmed = req.path.trim().to_string();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("path cannot be empty"));
    }
    let res = run_blocking(move || {
        edit_fstab_file(Path::new(&trimmed), req.mode, req.dry_run).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(FstabEditResponse {
        changed_lines: res.changed_lines,
        preview: res.preview,
    }))
}

async fn tool_selinux_audit(
    ApiJson(req): ApiJson<SelinuxAuditRequest>,
) -> ApiResult<SelinuxAuditResponse> {
    let res = avc_log_to_rules(&req.avc_log);
    Ok(Json(SelinuxAuditResponse {
        te_rules: res.te_rules,
        cil_rules: res.cil_rules,
        rule_count: res.rule_count,
    }))
}

async fn tool_te2cil(ApiJson(req): ApiJson<Te2CilRequest>) -> ApiResult<Te2CilResponse> {
    let cil_text = te_to_cil(&req.te_text);
    Ok(Json(Te2CilResponse { cil_text }))
}

async fn tool_mpk_inspect(
    ApiJson(req): ApiJson<MpkInspectRequest>,
) -> ApiResult<MpkInspectResponse> {
    let trimmed = req.path.trim().to_string();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("path cannot be empty"));
    }
    let entries = run_blocking(move || {
        let raw = inspect_mpk(Path::new(&trimmed)).map_err(ApiError::from)?;
        Ok(raw
            .into_iter()
            .map(|e| MpkInspectEntry {
                name: e.path,
                size_bytes: e.size,
                compressed_bytes: e.compressed_size,
            })
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(MpkInspectResponse { entries }))
}

// ============================================================================
// 7. Jobs, MCP & Real-Time WebSocket Event Stream Handlers
// ============================================================================

async fn list_jobs(State(state): State<AppState>) -> Json<JobsListResponse> {
    Json(JobsListResponse {
        jobs: state.engine.jobs().list_jobs(),
    })
}

async fn cancel_job(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<OkResponse> {
    if state.engine.jobs().get_job(&id).is_none() {
        return Err(ApiError::not_found(format!("job '{id}' not found")));
    }
    let _ = state.engine.jobs().cancel_job(&id);
    Ok(Json(OkResponse { ok: true }))
}

async fn handle_mcp(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<serde_json::Value>,
) -> Result<Response, ApiError> {
    let engine = Arc::clone(&state.engine);
    let resp =
        run_blocking(move || Ok(ck_engine::mcp::handle_mcp_request_optional(&engine, &body)))
            .await?;
    match resp {
        Some(value) => Ok(Json(value).into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

async fn ws_events(State(state): State<AppState>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws_connection(socket, state))
}

async fn update_status(State(state): State<AppState>) -> Json<UpdateStateSnapshot> {
    Json(state.updater.snapshot())
}

async fn update_check(State(state): State<AppState>) -> ApiResult<UpdateStateSnapshot> {
    state
        .updater
        .check()
        .await
        .map(Json)
        .map_err(ApiError::bad_request)
}

async fn update_download(State(state): State<AppState>) -> ApiResult<UpdateStateSnapshot> {
    state
        .updater
        .start_download()
        .map(Json)
        .map_err(ApiError::bad_request)
}

async fn update_cancel(State(state): State<AppState>) -> Json<UpdateStateSnapshot> {
    Json(state.updater.cancel_download())
}

async fn update_apply(State(state): State<AppState>) -> ApiResult<ApplyUpdateResult> {
    state
        .updater
        .apply(state.window.clone())
        .map(Json)
        .map_err(ApiError::bad_request)
}

async fn handle_ws_connection(socket: WebSocket, state: AppState) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let mut rx = state.engine.jobs().subscribe();

    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(ev) => {
                        match serde_json::to_string(&ev) {
                            Ok(payload) => {
                                if ws_tx.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                tracing::warn!("failed to serialize KitchenEvent: {err}");
                            }
                        }
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!("WebSocket event subscriber lagged by {skipped} events");
                        match serde_json::to_string(&WsResyncEvent {
                            kind: "resync",
                            skipped,
                        }) {
                            Ok(payload) => {
                                if ws_tx.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                tracing::warn!("failed to serialize resync event: {err}");
                            }
                        }
                    }
                    Err(RecvError::Closed) => {
                        break;
                    }
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Ping(payload))) => {
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        break;
                    }
                    Some(Err(_)) => {
                        break;
                    }
                    Some(Ok(_)) => {}
                }
            }
        }
    }

    let _ = ws_tx.close().await;
}
