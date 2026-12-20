//! Cervine Kitchen desktop application & headless HTTP/WebSocket server entrypoint.

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use anyhow::{Context, Result};
use ck_desktop::{
    build_router, cleanup_old_binaries, resolve_static_dir, AppState, DesktopShell, ServerOptions,
};
use ck_engine::{KitchenEngine, SettingsPatch};
use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use tokio::sync::oneshot;
use tracing_subscriber::EnvFilter;

const DEFAULT_WEB_LISTEN: &str = "127.0.0.1:17880";
const DEFAULT_DESKTOP_LISTEN: &str = "127.0.0.1:0";

#[derive(Debug, Parser)]
#[command(
    name = "cervine-kitchen",
    version,
    about = "Cervine Kitchen — Cross-platform Android ROM Engineering Workstation"
)]
struct Cli {
    /// Run headless HTTP + WebSocket server without opening a native desktop window.
    #[arg(long)]
    web: bool,

    /// Explicit listen address (e.g. 127.0.0.1:17880). Implies headless server mode.
    #[arg(long, value_name = "ADDR")]
    listen: Option<SocketAddr>,

    /// Override the workspace root directory containing ROM projects.
    #[arg(long, value_name = "PATH")]
    work_root: Option<PathBuf>,

    /// Explicit directory containing built frontend static assets (index.html, assets/).
    #[arg(long, value_name = "PATH")]
    static_dir: Option<PathBuf>,

    /// Enable permissive CORS headers for local frontend dev servers (e.g. Vite).
    #[arg(long)]
    dev_cors: bool,

    /// Open the web UI in the default system browser (implies headless server mode).
    #[arg(long)]
    open_browser: bool,

    /// Gracefully shut down the headless server when stdin reaches EOF (for parent-managed sidecars).
    #[arg(long)]
    exit_on_stdin_eof: bool,
}

fn default_config_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata)
                    .join("Cervine-Kitchen")
                    .join("settings.json");
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Cervine-Kitchen")
                    .join("settings.json");
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg)
                    .join("cervine-kitchen")
                    .join("settings.json");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join(".config")
                    .join("cervine-kitchen")
                    .join("settings.json");
            }
        }
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("settings.json")
}

fn init_engine(work_root_override: Option<PathBuf>) -> Result<Arc<KitchenEngine>> {
    if let Some(work_root) = work_root_override {
        let cfg_path = work_root.join(".cervine-kitchen.json");
        let engine = match KitchenEngine::from_config_path(cfg_path) {
            Ok(e) => e,
            Err(_) => KitchenEngine::with_work_root(&work_root),
        };
        let work_root_str = work_root.display().to_string();
        if engine.settings().work_root != work_root_str {
            let _ = engine.update_settings(SettingsPatch {
                work_root: Some(work_root_str),
                ..Default::default()
            });
        }
        return Ok(Arc::new(engine));
    }

    let cfg_path = default_config_path();
    let engine = match KitchenEngine::from_config_path(cfg_path.clone()) {
        Ok(e) => e,
        Err(err) => {
            tracing::warn!(
                "failed to load settings from {}: {err}; falling back to defaults",
                cfg_path.display()
            );
            KitchenEngine::new(ck_engine::KitchenSettings::default(), Some(cfg_path))
        }
    };
    Ok(Arc::new(engine))
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("cervine_kitchen=info,ck_desktop=info,tower_http=warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn run_headless(
    engine: Arc<KitchenEngine>,
    listen: SocketAddr,
    static_dir: Option<PathBuf>,
    dev_cors: bool,
    open_browser: bool,
    exit_on_stdin_eof: bool,
) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("failed to build Tokio runtime")?;

    rt.block_on(async move {
        let state = AppState::new(engine, false, None, static_dir);
        let router = build_router(state, ServerOptions { dev_cors });
        let listener = tokio::net::TcpListener::bind(listen)
            .await
            .with_context(|| format!("failed to bind HTTP server on {listen}"))?;
        let bound = listener.local_addr()?;
        let url = format!("http://{bound}/");

        tracing::info!("Cervine Kitchen server listening at {url}");
        {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "Cervine Kitchen listening on {url}");
            let _ = out.flush();
        }

        if open_browser {
            if let Err(err) = open::that(&url) {
                tracing::warn!("failed to open browser at {url}: {err}");
            }
        }

        let (eof_tx, eof_rx) = oneshot::channel::<()>();
        if exit_on_stdin_eof {
            std::thread::Builder::new()
                .name("ck-stdin-watchdog".to_string())
                .spawn(move || {
                    use std::io::Read;
                    let mut stdin = std::io::stdin().lock();
                    let mut buf = [0u8; 64];
                    loop {
                        match stdin.read(&mut buf) {
                            Ok(0) | Err(_) => {
                                let _ = eof_tx.send(());
                                break;
                            }
                            Ok(_) => {}
                        }
                    }
                })
                .ok();
        }

        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                if exit_on_stdin_eof {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {
                            tracing::info!("Shutdown signal received, stopping server...");
                        }
                        _ = eof_rx => {
                            tracing::info!("Parent stdin closed (EOF), stopping backend...");
                        }
                    }
                } else {
                    let _ = tokio::signal::ctrl_c().await;
                    tracing::info!("Shutdown signal received, stopping server...");
                }
            })
            .await
            .context("HTTP server terminated with error")?;

        Ok(())
    })
}

fn run_desktop(
    engine: Arc<KitchenEngine>,
    static_dir: Option<PathBuf>,
    dev_cors: bool,
) -> Result<()> {
    // `tao` requires the event loop to be created and run on the main thread.
    let shell = DesktopShell::new();
    let controller = shell.controller();
    let bind_addr: SocketAddr = DEFAULT_DESKTOP_LISTEN
        .parse()
        .expect("valid loopback ephemeral addr");

    let (ready_tx, ready_rx) = mpsc::channel::<Result<(SocketAddr, oneshot::Sender<()>)>>();

    std::thread::Builder::new()
        .name("ck-http-server".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    let _ =
                        ready_tx.send(Err(anyhow::anyhow!("failed to build Tokio runtime: {err}")));
                    return;
                }
            };

            rt.block_on(async move {
                let state = AppState::new(engine, true, Some(controller), static_dir);
                let router = build_router(state, ServerOptions { dev_cors });

                let listener = match tokio::net::TcpListener::bind(bind_addr).await {
                    Ok(l) => l,
                    Err(err) => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!(
                            "failed to bind local HTTP server on {bind_addr}: {err}"
                        )));
                        return;
                    }
                };

                let bound = match listener.local_addr() {
                    Ok(addr) => addr,
                    Err(err) => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!(
                            "failed to query local server address: {err}"
                        )));
                        return;
                    }
                };

                let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
                if ready_tx.send(Ok((bound, shutdown_tx))).is_err() {
                    return;
                }

                tracing::info!("Cervine Kitchen desktop backend bound to http://{bound}/");

                if let Err(err) = axum::serve(listener, router)
                    .with_graceful_shutdown(async {
                        let _ = shutdown_rx.await;
                    })
                    .await
                {
                    tracing::error!("desktop HTTP server exited with error: {err}");
                }
            });
        })
        .context("failed to spawn HTTP server thread")?;

    let (bound_addr, shutdown_tx) = ready_rx
        .recv()
        .context("HTTP server thread exited before binding")??;

    let url = format!("http://{bound_addr}/");
    let mut shutdown_slot = Some(shutdown_tx);
    shell.run(&url, move || {
        if let Some(tx) = shutdown_slot.take() {
            let _ = tx.send(());
        }
    })
}

#[cfg(target_os = "windows")]
fn attach_parent_console_if_cli() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }

    let wants_console = std::env::args_os().skip(1).any(|arg| {
        let s = arg.to_string_lossy();
        matches!(
            s.as_ref(),
            "--web" | "--listen" | "--open-browser" | "--help" | "-h" | "--version" | "-V"
        ) || s.starts_with("--listen=")
    });

    if wants_console {
        // Attach to parent terminal (PowerShell/cmd) when launched in GUI subsystem mode.
        // Safe no-op if a console is already attached or if no parent console exists.
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() -> Result<()> {
    #[cfg(target_os = "windows")]
    attach_parent_console_if_cli();

    init_tracing();
    cleanup_old_binaries();
    let cli = Cli::parse();

    let static_dir = resolve_static_dir(cli.static_dir.as_deref());
    if let Some(ref explicit) = cli.static_dir {
        if static_dir.is_none() {
            tracing::warn!(
                "requested --static-dir '{}' does not exist or is not a directory",
                explicit.display()
            );
        }
    }

    let engine = init_engine(cli.work_root)?;
    let headless = cli.web || cli.listen.is_some() || cli.open_browser;

    if headless {
        let listen = cli.listen.unwrap_or_else(|| {
            DEFAULT_WEB_LISTEN
                .parse()
                .expect("valid default web listen address")
        });
        run_headless(
            engine,
            listen,
            static_dir,
            cli.dev_cors,
            cli.open_browser,
            cli.exit_on_stdin_eof,
        )
    } else {
        run_desktop(engine, static_dir, cli.dev_cors)
    }
}
