//! Desktop shell for the existing production web client (HS2-5R706Q).
//! The local bridge belongs to this window; the Rust service it starts is independent.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
#[cfg(target_os = "macos")]
use window_floor::min_frame_height;
use window_floor::{MIN_INNER_HEIGHT, MIN_INNER_WIDTH};

mod bridge_supervisor;
mod close_lifecycle;
mod env_path;
mod host_features;
use close_lifecycle::{CloseLifecycle, caller_allowed};
mod external_links;
use external_links::{LinkRoute, download_allowed, navigation_route, new_window_route};
#[cfg(target_os = "macos")]
mod terminal_relay;
use tauri_plugin_opener::OpenerExt;
mod window_floor;

/// The window's local bridge process. `stopping` marks a deliberate stop at quit, which the
/// supervisor never mistakes for a crash (HS2-37Y34R).
struct BridgeChild {
    child: Mutex<Child>,
    stopping: AtomicBool,
}
struct DesktopClose {
    origin: String,
    lifecycle: Mutex<CloseLifecycle>,
}

#[tauri::command]
fn desktop_flush_complete(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: tauri::State<'_, DesktopClose>,
    request: String,
    success: bool,
) -> Result<(), String> {
    // The dynamic ACL also admits only this launch's exact origin and main webview.
    // Recheck the actual caller before mutating the close generation (HS2-E0H7S0).
    let webview: &tauri::Webview = window.as_ref();
    let actual_origin = window
        .url()
        .map_err(|_| "Could not validate desktop caller.")?
        .origin()
        .ascii_serialization();
    if !caller_allowed(
        webview.window().label(),
        webview.label(),
        &actual_origin,
        &state.origin,
    ) {
        return Err("Invalid desktop close caller.".into());
    }
    let exit = state
        .lifecycle
        .lock()
        .map_err(|_| "Could not validate desktop close request.")?
        .acknowledge(&request, success)?;
    if exit {
        app.exit(0);
    }
    Ok(())
}

/// HS2-1RGBCT: standby hides the cursor now, until the mouse moves, with AppKit's
/// `setHiddenUntilMouseMoves:`. WKWebView applies a CSS `cursor: none` only on the next pointer
/// move, so the arrow otherwise stays after the Standby button's click and after every rest.
/// `hidden: false` releases it when standby exits. Other platforms rely on the CSS rule.
#[tauri::command]
fn desktop_hide_cursor_until_moves(app: tauri::AppHandle, hidden: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    app.run_on_main_thread(move || {
        objc2_app_kit::NSCursor::setHiddenUntilMouseMoves(hidden);
    })
    .map_err(|error| error.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = (app, hidden);
    Ok(())
}

fn request_desktop_close(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<DesktopClose>() else {
        return;
    };
    // HS2-E0H7S0: boot/missing-window requests must not occupy a generation forever.
    let window = app.get_webview_window("main");
    let Ok(mut lifecycle) = state.lifecycle.lock() else {
        return;
    };
    let Some(request) = lifecycle.begin(window.is_some()) else {
        return;
    };
    drop(lifecycle);
    let Some(window) = window else {
        return;
    };
    let token = serde_json::to_string(&request).expect("close token is a string");
    // Listener-not-ready fails closed under the same bounded deadline as a stalled PUT.
    let _ = window.eval(format!("window.__HOTSHEET_DESKTOP_CLOSE__?.({token});"));
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(30));
        let Some(state) = app.try_state::<DesktopClose>() else {
            return;
        };
        let Ok(mut lifecycle) = state.lifecycle.lock() else {
            return;
        };
        if !lifecycle.cancel(&request) {
            return;
        }
        drop(lifecycle);
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.eval(format!(
                "if (window.__HOTSHEET_DESKTOP_CLOSE_CANCEL__) {{ window.__HOTSHEET_DESKTOP_CLOSE_CANCEL__({token}); }} else {{ alert('Local changes could not be saved. Hot Sheet will stay open. Try closing again.'); }}"
            ));
        }
    });
}

fn required(root: &Path, relative: &str) -> Result<PathBuf, Box<dyn Error>> {
    let path = root.join(relative);
    if !path.is_file() {
        return Err(format!("Hot Sheet desktop resource is missing: {relative}").into());
    }
    Ok(path)
}

fn launch_bridge(
    root: &Path,
    binaries: &Path,
    storage: &Path,
    port: u16,
) -> Result<(Child, tauri::Url), Box<dyn Error>> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let ready = std::env::temp_dir().join(format!(
        "hotsheet-desktop-{}-{nonce}.json",
        std::process::id()
    ));
    let node = required(binaries, "node")?;
    let script = required(root, "dist-host/local-host.mjs")?;
    let mut child = Command::new(node)
        .arg(script)
        // Port 0 picks an ephemeral port at launch; a relaunch asks for the same one (HS2-37Y34R).
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        // HS2-ZF70Y9: `--feature ux-demo` on the app's command line reaches its local host.
        .args(host_features::forwarded_feature_arguments(
            std::env::args_os()
                .skip(1)
                .map(|argument| argument.to_string_lossy().into_owned()),
        ))
        .env("HOTSHEET_REPO_ROOT", root)
        .env(env_path::STORAGE_DIRECTORY_ENV, storage)
        .env(
            "HOTSHEET_SERVER_BIN",
            required(binaries, "hotsheet-server")?,
        )
        .env("HOTSHEET_CLI_BIN", required(binaries, "hotsheet-cli")?)
        .env(
            "HOTSHEET_MIGRATE_BIN",
            required(binaries, "hotsheet-migrate")?,
        )
        .env("HOTSHEET_MCP_BIN", required(binaries, "hotsheet-mcp")?)
        .env(
            "HOTSHEET_MIGRATOR",
            required(root, "migrator/src/export.mjs")?,
        )
        .env("HOTSHEET_CLIENT_READY_FILE", &ready)
        .env("HOTSHEET_HOST_EXIT_ON_STDIN_EOF", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;

    let deadline = Instant::now() + Duration::from_secs(30);
    let result = loop {
        if let Ok(contents) = fs::read_to_string(&ready)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&contents)
            && let Some(url) = value.get("url").and_then(serde_json::Value::as_str)
        {
            break tauri::Url::parse(url).map_err(|error| error.into());
        }
        if let Some(status) = child.try_wait()? {
            break Err(format!("Hot Sheet local bridge exited during startup: {status}").into());
        }
        if Instant::now() >= deadline {
            break Err("Hot Sheet local bridge did not start within 30 seconds".into());
        }
        thread::sleep(Duration::from_millis(50));
    };
    let _ = fs::remove_file(&ready);
    match result {
        Ok(url) => Ok((child, url)),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

fn stop_bridge(bridge: &BridgeChild) {
    bridge.stopping.store(true, Ordering::SeqCst);
    let Ok(mut child) = bridge.child.lock() else {
        return;
    };
    // Closing the pipe lets the Node bridge close its sockets and remove its
    // temporary snapshot. The independently launched Rust server stays alive.
    child.stdin.take();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// What a relaunch needs to start the same bridge again.
struct BridgeLaunch {
    root: PathBuf,
    binaries: PathBuf,
    storage: PathBuf,
    url: tauri::Url,
}

/// The real bridge behind [`bridge_supervisor::supervise`] (HS2-37Y34R).
struct SupervisedBridge {
    app: tauri::AppHandle,
    bridge: Arc<BridgeChild>,
    launch: BridgeLaunch,
}

impl bridge_supervisor::Bridge for SupervisedBridge {
    fn exited(&mut self) -> bool {
        self.bridge
            .child
            .lock()
            .map(|mut child| matches!(child.try_wait(), Ok(Some(_))))
            .unwrap_or(false)
    }

    fn relaunch(&mut self) -> Result<(), String> {
        let port = self.launch.url.port().ok_or("the bridge URL has no port")?;
        let (mut child, url) = launch_bridge(
            &self.launch.root,
            &self.launch.binaries,
            &self.launch.storage,
            port,
        )
        .map_err(|error| error.to_string())?;
        // The close capability and navigation rules are bound to the original origin.
        if url.origin() != self.launch.url.origin() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the bridge restarted on another origin: {url}"));
        }
        {
            let mut current = self
                .bridge
                .child
                .lock()
                .map_err(|_| "bridge lock poisoned")?;
            if self.bridge.stopping.load(Ordering::SeqCst) {
                drop(current);
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
            *current = child;
        }
        Ok(())
    }

    fn reload(&mut self) -> Result<(), String> {
        if let Some(window) = self.app.get_webview_window("main") {
            window
                .navigate(self.launch.url.clone())
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn degraded(&mut self, degraded: bool) {
        if let Some(window) = self.app.get_webview_window("main") {
            let _ = window.set_title(if degraded {
                "Hot Sheet 2 — local bridge stopped, retrying (quit and reopen to restart now)"
            } else {
                "Hot Sheet 2"
            });
        }
    }

    fn sleep(&mut self, duration: Duration) {
        thread::sleep(duration);
    }

    fn now(&self) -> Instant {
        Instant::now()
    }
}

fn spawn_bridge_supervisor(app: tauri::AppHandle, bridge: Arc<BridgeChild>, launch: BridgeLaunch) {
    thread::spawn(move || {
        let stopping = bridge.clone();
        let mut supervised = SupervisedBridge {
            app,
            bridge,
            launch,
        };
        bridge_supervisor::supervise(&stopping.stopping, &mut supervised);
    });
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            desktop_flush_complete,
            desktop_hide_cursor_until_moves
        ])
        .setup(|app| {
            let url = if cfg!(debug_assertions) {
                tauri::Url::parse("http://127.0.0.1:4175/")?
            } else {
                let root = app.path().resource_dir()?;
                let executable = std::env::current_exe()?;
                let binaries = executable
                    .parent()
                    .ok_or("Hot Sheet executable has no parent directory")?;
                let storage = env_path::resolve_storage_directory(
                    std::env::var_os(env_path::STORAGE_DIRECTORY_ENV),
                    || {
                        app.path()
                            .app_data_dir()
                            .map(|data| data.join("browser-preferences-v1"))
                    },
                )?;
                // HS2-HYF56Y: launched from the Dock, the app is in a healthy desktop session,
                // the moment the relay can be installed; servers it starts then launch their
                // terminal brokers through it.
                #[cfg(target_os = "macos")]
                terminal_relay::ensure_installed(
                    &required(binaries, "hotsheet-cli")?,
                    &required(binaries, "hotsheet-server")?,
                );
                let (child, url) = launch_bridge(&root, binaries, &storage, 0)?;
                let bridge = Arc::new(BridgeChild {
                    child: Mutex::new(child),
                    stopping: AtomicBool::new(false),
                });
                app.manage(bridge.clone());
                spawn_bridge_supervisor(
                    app.handle().clone(),
                    bridge,
                    BridgeLaunch {
                        root: root.clone(),
                        binaries: binaries.to_path_buf(),
                        storage: storage.clone(),
                        url: url.clone(),
                    },
                );
                let origin = url.origin().ascii_serialization();
                app.add_capability(
                    serde_json::json!({
                        "identifier": "desktop-local-close",
                        "windows": ["main"],
                        "webviews": ["main"],
                        "local": false,
                        "remote": { "urls": [format!("{origin}/*")] },
                        "permissions": [
                            "allow-desktop-flush-complete",
                            // HS2-1RGBCT: standby hides the cursor until the mouse moves.
                            "allow-desktop-hide-cursor-until-moves",
                            // HS2-15W35F: the window chrome follows the app's pinned theme.
                            "core:window:allow-set-theme",
                            "notification:allow-is-permission-granted",
                            "notification:allow-request-permission",
                            "notification:allow-notify"
                        ]
                    })
                    .to_string(),
                )?;
                app.manage(DesktopClose {
                    origin,
                    lifecycle: Mutex::new(CloseLifecycle::default()),
                });
                url
            };
            // HS2-0A7FWS: links and window.open targets open in the system browser or mail client;
            // the webview itself only ever shows the app.
            let app_url = url.clone();
            let opener_for_windows = app.handle().clone();
            let opener_for_navigation = app.handle().clone();
            let download_origin = url.clone();
            let mut window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                // HS2-6GZ1XX: save the app's own downloads into Downloads (wry's default
                // destination); without a handler WebKit cancels every download.
                .on_download(move |_webview, event| match event {
                    tauri::webview::DownloadEvent::Requested { url, .. } => {
                        download_allowed(&url, &download_origin)
                    }
                    _ => true,
                })
                .on_new_window(move |target, _features| {
                    if new_window_route(&target) == LinkRoute::System {
                        let _ = opener_for_windows
                            .opener()
                            .open_url(target.as_str(), None::<&str>);
                    }
                    tauri::webview::NewWindowResponse::Deny
                })
                .on_navigation(move |target| match navigation_route(target, &app_url) {
                    LinkRoute::System => {
                        let _ = opener_for_navigation
                            .opener()
                            .open_url(target.as_str(), None::<&str>);
                        false
                    }
                    LinkRoute::InApp => true,
                    LinkRoute::Ignore => false,
                });
            if !cfg!(debug_assertions) {
                window =
                    window.initialization_script("window.__HOTSHEET_DESKTOP_STORAGE__ = true;");
            }
            let window = window
                .title("Hot Sheet 2")
                .inner_size(1280.0, 840.0)
                // The 600px height is the AppShell floor, which the host enforces (HS2-K0DMGD).
                // Narrow windows use the phone layout, which has no floor.
                .min_inner_size(MIN_INNER_WIDTH, MIN_INNER_HEIGHT)
                .build()?;
            // HS2-Z2ZZ40: the builder's minimum bounds the frame on macOS, where the title bar
            // overlays the content; raise it by the covered height (window_floor.rs).
            #[cfg(target_os = "macos")]
            if let Ok(ns_window) = window.ns_window() {
                // SAFETY: `ns_window` is the live NSWindow of the window just built; setup runs
                // on the main thread, and both reads have no other preconditions.
                let ns_window = unsafe { &*ns_window.cast::<objc2_app_kit::NSWindow>() };
                let height = min_frame_height(
                    ns_window.frame().size.height,
                    ns_window.contentLayoutRect().size.height,
                );
                window.set_min_size(Some(tauri::LogicalSize::new(MIN_INNER_WIDTH, height)))?;
            }
            #[cfg(not(target_os = "macos"))]
            let _ = window;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build Hot Sheet desktop app");
    app.run(|app, event| {
        match &event {
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "main" && app.try_state::<DesktopClose>().is_some() => {
                api.prevent_close();
                request_desktop_close(app);
            }
            RunEvent::ExitRequested { api, .. } => {
                if let Some(state) = app.try_state::<DesktopClose>() {
                    let allowed = state
                        .lifecycle
                        .lock()
                        .map(|gate| gate.allowed())
                        .unwrap_or(false);
                    if !allowed {
                        api.prevent_exit();
                        request_desktop_close(app);
                    }
                }
            }
            _ => {}
        }
        if let RunEvent::Exit = event
            && let Some(bridge) = app.try_state::<Arc<BridgeChild>>()
        {
            stop_bridge(&bridge);
        }
    });
}
