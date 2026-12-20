//! Native desktop window shell built on `tao` + `wry` hosting the local web UI
//! inside a platform-polished resizable OS window with native icons, titlebar drag,
//! and window controls.

use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::sync::mpsc;
use std::sync::Arc;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon_256.png");

/// Loads the embedded 256x256 Cervine Kitchen application icon for runtime window/taskbar chrome.
pub fn load_app_icon() -> Option<Icon> {
    let decoded = match image::load_from_memory(APP_ICON_PNG) {
        Ok(img) => img.into_rgba8(),
        Err(err) => {
            tracing::warn!("failed to decode embedded app icon PNG: {err}");
            return None;
        }
    };
    let (width, height) = decoded.dimensions();
    match Icon::from_rgba(decoded.into_raw(), width, height) {
        Ok(icon) => Some(icon),
        Err(err) => {
            tracing::warn!("failed to construct native window icon: {err}");
            None
        }
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_rounded_corners(window: &tao::window::Window) {
    use std::ffi::c_void;
    use tao::platform::windows::WindowExtWindows;

    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_ROUND: u32 = 2;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let hwnd = window.hwnd();
    let preference = DWMWCP_ROUND;
    // Best-effort: applies native Windows 11 rounded corners and cleanly no-ops on Windows 10.
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&preference as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    if hr != 0 {
        tracing::debug!(
            "DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE) returned HRESULT 0x{:08x}",
            hr as u32
        );
    }
}

#[cfg(target_os = "macos")]
fn init_macos_menu() -> Option<muda::Menu> {
    use muda::{Menu, PredefinedMenuItem, Submenu};

    let menu = Menu::new();

    let app_menu = Submenu::with_items(
        "Cervine Kitchen",
        true,
        &[
            &PredefinedMenuItem::about(Some("About Cervine Kitchen"), None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::services(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::quit(None),
        ],
    )
    .ok()?;

    let edit_menu = Submenu::with_items(
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )
    .ok()?;

    let window_menu = Submenu::with_items(
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(None),
            &PredefinedMenuItem::maximize(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::close_window(None),
        ],
    )
    .ok()?;

    menu.append_items(&[&app_menu, &edit_menu, &window_menu])
        .ok()?;
    menu.init_for_nsapp();
    Some(menu)
}

/// Window control commands dispatched from `POST /api/window/action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    Minimize,
    MaximizeToggle,
    Close,
    DragWindow,
}

/// Thread-safe handle used by HTTP handlers to control the native desktop window.
#[derive(Clone)]
pub struct WindowController {
    dispatch: Arc<dyn Fn(WindowCommand) -> Result<(), String> + Send + Sync>,
}

impl WindowController {
    /// Creates a controller backed by a `tao` event-loop proxy.
    pub fn from_proxy(proxy: EventLoopProxy<WindowCommand>) -> Self {
        let proxy = Mutex::new(proxy);
        Self {
            dispatch: Arc::new(move |cmd| {
                proxy
                    .lock()
                    .send_event(cmd)
                    .map_err(|_| "desktop window event loop is closed".to_string())
            }),
        }
    }

    /// Creates a controller backed by an `mpsc::Sender` (useful for tests or custom bridges).
    pub fn from_channel(tx: mpsc::Sender<WindowCommand>) -> Self {
        let tx = Mutex::new(tx);
        Self {
            dispatch: Arc::new(move |cmd| {
                tx.lock()
                    .send(cmd)
                    .map_err(|_| "window command receiver is closed".to_string())
            }),
        }
    }

    /// Dispatches a window control command to the UI event loop.
    pub fn send(&self, cmd: WindowCommand) -> Result<(), String> {
        (self.dispatch)(cmd)
    }
}

/// Native desktop window shell owning the main-thread `tao` event loop.
pub struct DesktopShell {
    event_loop: EventLoop<WindowCommand>,
    controller: WindowController,
}

impl DesktopShell {
    /// Initializes the `tao` event loop on the current (main) thread and returns a shell
    /// whose [`WindowController`] can be injected into `AppState` before starting the server.
    pub fn new() -> Self {
        let event_loop = EventLoopBuilder::<WindowCommand>::with_user_event().build();
        let controller = WindowController::from_proxy(event_loop.create_proxy());
        Self {
            event_loop,
            controller,
        }
    }

    /// Returns a cloneable controller for sending [`WindowCommand`] events to the window.
    pub fn controller(&self) -> WindowController {
        self.controller.clone()
    }

    /// Creates the native window (`1320 x 840`, min `960 x 640`), attaches the
    /// platform WebView navigated to `url`, and runs the UI event loop until the window closes.
    /// Invokes `on_shutdown` once before exiting so the background HTTP server can shut down cleanly.
    pub fn run<F>(self, url: &str, on_shutdown: F) -> Result<()>
    where
        F: FnOnce() + Send + 'static,
    {
        let app_icon = load_app_icon();

        let mut window_builder = WindowBuilder::new()
            .with_title("Cervine Kitchen")
            .with_inner_size(LogicalSize::new(1320.0, 840.0))
            .with_min_inner_size(LogicalSize::new(960.0, 640.0))
            .with_resizable(true);

        #[cfg(target_os = "windows")]
        {
            use tao::platform::windows::WindowBuilderExtWindows;
            window_builder = window_builder
                .with_decorations(false)
                .with_undecorated_shadow(true)
                .with_window_icon(app_icon.clone())
                .with_taskbar_icon(app_icon);
        }

        #[cfg(target_os = "macos")]
        {
            use tao::platform::macos::WindowBuilderExtMacOS;
            // `with_decorations(true)` must be called before macOS titlebar modifiers in `tao` 0.31.
            window_builder = window_builder
                .with_decorations(true)
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(true)
                .with_window_icon(app_icon);
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            window_builder = window_builder
                .with_decorations(false)
                .with_window_icon(app_icon);
        }

        let window = window_builder
            .build(&self.event_loop)
            .context("failed to create native desktop window")?;

        #[cfg(target_os = "windows")]
        apply_windows_rounded_corners(&window);

        #[cfg(target_os = "macos")]
        let _macos_menu = init_macos_menu();

        let builder = WebViewBuilder::new().with_url(url);

        #[cfg(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
        ))]
        let webview = {
            use tao::platform::unix::WindowExtUnix;
            use wry::WebViewBuilderExtUnix;
            let vbox = window
                .default_vbox()
                .context("GTK default vbox unavailable")?;
            builder
                .build_gtk(vbox)
                .context("failed to create WebKitGTK webview")?
        };

        #[cfg(not(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
        )))]
        let webview = builder
            .build(&window)
            .context("failed to create native webview")?;

        let mut shutdown_cb = Some(on_shutdown);
        let mut fire_shutdown = move || {
            if let Some(cb) = shutdown_cb.take() {
                cb();
            }
        };

        self.event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;

            // Keep the webview (and macOS menu bar) alive for the lifetime of the event loop.
            let _ = &webview;
            #[cfg(target_os = "macos")]
            let _ = &_macos_menu;

            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    fire_shutdown();
                    *control_flow = ControlFlow::Exit;
                }
                Event::UserEvent(cmd) => match cmd {
                    WindowCommand::Minimize => {
                        window.set_minimized(true);
                    }
                    WindowCommand::MaximizeToggle => {
                        window.set_maximized(!window.is_maximized());
                    }
                    WindowCommand::Close => {
                        fire_shutdown();
                        *control_flow = ControlFlow::Exit;
                    }
                    WindowCommand::DragWindow => {
                        let _ = window.drag_window();
                    }
                },
                Event::LoopDestroyed => {
                    fire_shutdown();
                }
                _ => {}
            }
        });
    }
}

impl Default for DesktopShell {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_app_icon_decodes_and_builds() {
        let decoded = image::load_from_memory(APP_ICON_PNG)
            .expect("embedded icon_256.png must decode")
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (256, 256));
        assert!(
            load_app_icon().is_some(),
            "native window Icon::from_rgba must succeed"
        );
    }
}
