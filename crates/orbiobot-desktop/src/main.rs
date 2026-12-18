//! Orbiobot Desktop entry point.
//!
//! Phase 3 starts with device pairing: load or create the Ed25519 identity in
//! the OS keychain, pair one computer, then show every platform connection on
//! that device.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(unexpected_cfgs)]

mod app;
mod autostart;
mod config;
mod secrets;
mod text_input;
mod theme;
mod tray;
mod update;
mod version;
mod wm;

use std::sync::mpsc;
use std::time::Duration;

use gpui::{
    App, AppContext, Application, AsyncApp, Bounds, KeyBinding, Size, WindowBounds, WindowOptions,
    point, px, size,
};
use orbiobot_client::DeviceIdentity;

use crate::tray::TrayCommand;

use crate::secrets::SecretStore;

fn main() {
    init_log_file();
    eprintln!("[boot] Orbiobot Desktop {} starting", version::VERSION);

    let _instance_lock = single_instance_lock();
    let demo = std::env::args().any(|arg| arg == "--demo")
        || std::env::var("ORBIOBOT_DEMO")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
    let mut config = config::load();
    let identity = if demo {
        DeviceIdentity::generate()
    } else {
        let mut store = secrets::KeyringStore::default();
        match store
            .get(secrets::DEVICE_PRIVATE_KEY)
            .and_then(|value| DeviceIdentity::from_secret_base64(&value).ok())
        {
            Some(identity) => identity,
            None => {
                let identity = DeviceIdentity::generate();
                store.set(secrets::DEVICE_PRIVATE_KEY, identity.secret_base64());
                // A device ID without its key cannot sign requests. Start the
                // pairing flow again instead of silently creating a new device.
                if config.device_id.is_some() {
                    config.device_id = None;
                    let _ = config::save(&config);
                }
                identity
            }
        }
    };

    // Tray commands flow from the tray thread to the GPUI thread.
    let (tray_tx, tray_rx) = mpsc::channel::<TrayCommand>();
    tray::spawn_tray(tray_tx);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Application::new().run(move |cx: &mut App| {
            #[cfg(target_os = "macos")]
            tray::main_thread_tray();
            cx.bind_keys([
                KeyBinding::new("backspace", text_input::Backspace, None),
                KeyBinding::new("delete", text_input::Delete, None),
                KeyBinding::new("left", text_input::Left, None),
                KeyBinding::new("right", text_input::Right, None),
                KeyBinding::new("shift-left", text_input::SelectLeft, None),
                KeyBinding::new("shift-right", text_input::SelectRight, None),
                KeyBinding::new("cmd-a", text_input::SelectAll, None),
                KeyBinding::new("ctrl-a", text_input::SelectAll, None),
                KeyBinding::new("cmd-v", text_input::Paste, None),
                KeyBinding::new("ctrl-v", text_input::Paste, None),
                KeyBinding::new("cmd-c", text_input::Copy, None),
                KeyBinding::new("ctrl-c", text_input::Copy, None),
                KeyBinding::new("cmd-x", text_input::Cut, None),
                KeyBinding::new("ctrl-x", text_input::Cut, None),
                KeyBinding::new("home", text_input::Home, None),
                KeyBinding::new("end", text_input::End, None),
                KeyBinding::new("enter", app::SubmitPairing, None),
            ]);

            let window_bounds = if config.window_width >= 600 && config.window_height >= 680 {
                WindowBounds::Windowed(Bounds {
                    origin: point(px(config.window_x as f32), px(config.window_y as f32)),
                    size: size(
                        px(config.window_width as f32),
                        px(config.window_height as f32),
                    ),
                })
            } else {
                WindowBounds::centered(
                    Size {
                        width: px(680.0),
                        height: px(780.0),
                    },
                    cx,
                )
            };
            let options = WindowOptions {
                window_bounds: Some(window_bounds),
                window_min_size: Some(Size {
                    width: px(600.0),
                    height: px(680.0),
                }),
                ..Default::default()
            };

            let text_input = cx.new(|cx| text_input::TextInput::new("ABCD-EFGH-...", cx));
            let fansly_input = cx.new(|cx| {
                text_input::TextInput::new("https://fansly.com/managementsession/claim/...", cx)
            });
            let onlyfans_input = cx.new(|cx| {
                text_input::TextInput::new("curl 'https://onlyfans.com/api2/v2/users/me' ...", cx)
            });
            let root = cx.new(|cx| {
                app::RootView::new(
                    config,
                    identity,
                    text_input,
                    fansly_input,
                    onlyfans_input,
                    demo,
                    cx,
                )
            });
            let built = cx.open_window(options, |window, cx| {
                window.set_window_title("Orbiobot Desktop");
                window.set_app_id("orbiobot-desktop");
                window.on_window_should_close(cx, |window, _cx| {
                    save_window_bounds(window.bounds());
                    if tray::available() {
                        eprintln!("[window] close requested -> hiding to tray");
                        app::queue_tray_hint();
                        wm::hide_to_tray();
                        #[cfg(not(target_os = "windows"))]
                        window.minimize_window();
                        false
                    } else {
                        true
                    }
                });
                root.clone()
            });

            match built {
                Ok(handle) => {
                    std::mem::forget(cx.spawn(async move |cx: &mut AsyncApp| {
                        loop {
                            tray::apply_tone_if_changed();
                            while let Ok(command) = tray_rx.try_recv() {
                                match command {
                                    TrayCommand::Show => {
                                        wm::restore_from_tray();
                                        let _ = cx.update(|cx| {
                                            let _ = handle.update(cx, |_, window, _| {
                                                window.activate_window();
                                            });
                                        });
                                    }
                                    TrayCommand::SyncNow => {
                                        let _ = cx.update(|cx| {
                                            let _ = handle.update(cx, |view, _, cx| {
                                                view.sync_now(cx, false);
                                            });
                                        });
                                    }
                                    TrayCommand::Quit => {
                                        let _ = cx.update(|cx| cx.quit());
                                    }
                                }
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(150))
                                .await;
                        }
                    }));
                }
                Err(error) => eprintln!("[boot] could not open window: {error:?}"),
            }
        });
    }));

    if result.is_err() {
        eprintln!("[boot] the application exited during startup");
    }
}

/// One app per computer. The lock is held for the process lifetime; a second
/// launch exits before it touches the keychain or starts a second tray.
fn single_instance_lock() -> Option<std::fs::File> {
    let dir = config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("instance.lock"))
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            eprintln!("[boot] Orbiobot Desktop is already running");
            std::process::exit(0);
        }
        Err(std::fs::TryLockError::Error(error)) => {
            eprintln!("[boot] could not acquire instance lock: {error}");
            Some(file)
        }
    }
}

fn save_window_bounds(bounds: Bounds<gpui::Pixels>) {
    let width = f32::from(bounds.size.width) as u32;
    let height = f32::from(bounds.size.height) as u32;
    if width < 600 || height < 680 {
        return;
    }
    let mut config = config::load();
    config.window_x = f32::from(bounds.origin.x) as i32;
    config.window_y = f32::from(bounds.origin.y) as i32;
    config.window_width = width;
    config.window_height = height;
    let _ = config::save(&config);
}

fn init_log_file() {
    use std::io::Write;
    let dir = config::log_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("desktop.log"))
    {
        let _ = writeln!(
            file,
            "{} [boot] Orbiobot Desktop {} starting",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0),
            version::VERSION
        );
    }
}
