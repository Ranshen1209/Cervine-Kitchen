//! Cervine Kitchen desktop shell and local HTTP/WebSocket API server.

pub mod server;
pub mod window;

pub use server::{build_router, resolve_static_dir, AppState, ServerOptions};
pub use window::{load_app_icon, DesktopShell, WindowCommand, WindowController};
