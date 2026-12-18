//! System tray for Orbiobot Desktop.
//!
//! Platform rules (tray-icon 0.21):
//! - Linux: a GTK event loop must run on the thread that created the tray.
//! - Windows: a win32 message pump must run on the tray thread.
//! - macOS: the tray must be created on the main thread (GPUI owns it).
//!
//! All platforms forward menu picks over a generic mpsc channel as
//! [`TrayCommand`], which the GPUI thread polls in `main.rs`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use tray_icon::{
    TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    SyncNow,
    Quit,
}

/// The tray icon's colour state, mirroring connection health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Tone {
    /// Connected and syncing: the normal brand icon.
    Ok = 0,
    /// One of two connected platforms needs attention: amber.
    Warn = 1,
    /// Every connected platform needs attention: red.
    Alert = 2,
    /// Not connected, paused or setup incomplete: grey.
    Muted = 3,
}

impl Tone {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Warn,
            2 => Self::Alert,
            3 => Self::Muted,
            _ => Self::Ok,
        }
    }
}

static TONE: AtomicU8 = AtomicU8::new(Tone::Muted as u8);
static APPLIED: AtomicU8 = AtomicU8::new(255);
static TRAY_AVAILABLE: AtomicBool = AtomicBool::new(false);
static STATUS: OnceLock<std::sync::Mutex<StatusText>> = OnceLock::new();

/// Set the desired tray tone. Cheap and idempotent. The tray thread picks it
/// up on its next tick.
pub fn set_tone(tone: Tone) {
    TONE.store(tone as u8, Ordering::SeqCst);
}

pub fn available() -> bool {
    TRAY_AVAILABLE.load(Ordering::SeqCst)
}

#[derive(Default)]
struct StatusText {
    wanted: String,
    applied: String,
}

/// Update the tray tooltip. It names the platform that needs reconnecting so
/// the colours are never ambiguous.
pub fn set_status(text: impl Into<String>) {
    let cell = STATUS.get_or_init(|| std::sync::Mutex::new(StatusText::default()));
    if let Ok(mut status) = cell.lock() {
        status.wanted = text.into();
    }
}

fn pending_status() -> Option<String> {
    let cell = STATUS.get_or_init(|| std::sync::Mutex::new(StatusText::default()));
    let mut status = cell.lock().ok()?;
    if status.wanted.is_empty() || status.wanted == status.applied {
        return None;
    }
    status.applied = status.wanted.clone();
    Some(status.wanted.clone())
}

fn apply_status(tray: &TrayIcon) {
    if let Some(text) = pending_status() {
        let _ = tray.set_tooltip(Some(text));
    }
}

fn pending_tone() -> Option<Tone> {
    let wanted = TONE.load(Ordering::SeqCst);
    let applied = APPLIED.load(Ordering::SeqCst);
    if applied == wanted {
        return None;
    }
    APPLIED.store(wanted, Ordering::SeqCst);
    Some(Tone::from_u8(wanted))
}

static TRAY_TX: OnceLock<Sender<TrayCommand>> = OnceLock::new();

pub const MENU_ID_SHOW: &str = "show";
pub const MENU_ID_SYNC: &str = "sync-now";
pub const MENU_ID_QUIT: &str = "quit";

fn icon_from(bytes: &[u8]) -> Option<tray_icon::Icon> {
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    tray_icon::Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn icon_for(tone: Tone) -> Option<tray_icon::Icon> {
    match tone {
        Tone::Ok => icon_from(include_bytes!("../assets/icon-tray.png")),
        Tone::Warn => icon_from(include_bytes!("../assets/icon-warn.png")),
        Tone::Alert => icon_from(include_bytes!("../assets/icon-alert.png")),
        Tone::Muted => icon_from(include_bytes!("../assets/icon-muted.png")),
    }
}

fn build_tray() -> Option<TrayIcon> {
    let menu = Menu::new();
    let show = MenuItem::with_id(MENU_ID_SHOW, "Show Orbiobot", true, None);
    let sync = MenuItem::with_id(MENU_ID_SYNC, "Sync now", true, None);
    let quit = MenuItem::with_id(MENU_ID_QUIT, "Quit Orbiobot", true, None);
    let _ = menu.append_items(&[&show, &sync, &quit]);

    let builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Orbiobot Desktop")
        .with_title("Orbiobot");
    let builder = match icon_for(Tone::Muted) {
        Some(icon) => builder.with_icon(icon),
        None => builder,
    };
    match builder.build() {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("[tray] could not create tray icon: {error}");
            None
        }
    }
}

/// Spawn the tray. On Linux/Windows this starts a dedicated thread with the
/// required event pump; on macOS the caller invokes [`main_thread_tray`] from
/// GPUI's run callback.
pub fn spawn_tray(tx: Sender<TrayCommand>) {
    let _ = TRAY_TX.set(tx);
    forward_menu_events();

    #[cfg(target_os = "linux")]
    {
        std::thread::Builder::new()
            .name("orbiobot-tray".into())
            .spawn(linux_tray_main)
            .map(|_| eprintln!("[tray] linux tray thread spawned"))
            .unwrap_or_else(|error| eprintln!("[tray] failed to spawn tray thread: {error:?}"));
    }

    #[cfg(target_os = "windows")]
    {
        std::thread::Builder::new()
            .name("orbiobot-tray".into())
            .spawn(windows_tray_main)
            .map(|_| eprintln!("[tray] windows tray thread spawned"))
            .unwrap_or_else(|error| eprintln!("[tray] failed to spawn tray thread: {error:?}"));
    }
}

#[cfg(target_os = "macos")]
thread_local! {
    static MAC_TRAY: std::cell::RefCell<Option<TrayIcon>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(target_os = "macos")]
pub fn main_thread_tray() {
    match build_tray() {
        Some(tray) => {
            MAC_TRAY.with(|cell| *cell.borrow_mut() = Some(tray));
            TRAY_AVAILABLE.store(true, Ordering::SeqCst);
            eprintln!("[tray] macos tray created on main thread");
        }
        None => TRAY_AVAILABLE.store(false, Ordering::SeqCst),
    }
}

/// Apply the pending tone on macOS (the main thread owns the icon). Linux and
/// Windows apply it inside their tray event loops.
pub fn apply_tone_if_changed() {
    #[cfg(target_os = "macos")]
    if let Some(tone) = pending_tone()
        && let Some(icon) = icon_for(tone)
    {
        MAC_TRAY.with(|cell| {
            if let Some(tray) = cell.borrow().as_ref() {
                let _ = tray.set_icon(Some(icon));
                apply_status(tray);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pending_tone();
    }
}

fn forward_menu_events() {
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let command = match event.id.0.as_str() {
            MENU_ID_SHOW => Some(TrayCommand::Show),
            MENU_ID_SYNC => Some(TrayCommand::SyncNow),
            MENU_ID_QUIT => Some(TrayCommand::Quit),
            _ => None,
        };
        if let Some(command) = command
            && let Some(tx) = TRAY_TX.get()
        {
            let _ = tx.send(command);
        }
    }));
}

#[cfg(target_os = "linux")]
fn linux_tray_main() {
    use std::time::Duration;
    if let Err(error) = gtk::init() {
        eprintln!("[tray] gtk init failed ({error:?}) - running without a tray icon");
        TRAY_AVAILABLE.store(false, Ordering::SeqCst);
        return;
    }
    let Some(tray) = build_tray() else {
        TRAY_AVAILABLE.store(false, Ordering::SeqCst);
        return;
    };
    let tray = std::rc::Rc::new(tray);
    TRAY_AVAILABLE.store(true, Ordering::SeqCst);
    eprintln!("[tray] tray icon created, entering gtk loop");

    let poll = tray.clone();
    glib::timeout_add_local(Duration::from_millis(1500), move || {
        if let Some(tone) = pending_tone()
            && let Some(icon) = icon_for(tone)
        {
            let _ = poll.set_icon(Some(icon));
        }
        apply_status(&poll);
        glib::ControlFlow::Continue
    });

    gtk::main();
    std::mem::forget(tray);
    eprintln!("[tray] gtk main loop exited");
}

#[cfg(target_os = "windows")]
fn windows_tray_main() {
    let Some(tray) = build_tray() else {
        TRAY_AVAILABLE.store(false, Ordering::SeqCst);
        return;
    };
    let tray = std::rc::Rc::new(tray);
    TRAY_AVAILABLE.store(true, Ordering::SeqCst);
    eprintln!("[tray] tray icon created, pumping win32 messages");
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
            TranslateMessage, WM_QUIT,
        };
        let mut message: MSG = std::mem::zeroed();
        'pump: loop {
            let _ = MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 1500, QS_ALLINPUT);
            while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    break 'pump;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if let Some(tone) = pending_tone()
                && let Some(icon) = icon_for(tone)
            {
                let _ = tray.set_icon(Some(icon));
            }
            apply_status(&tray);
        }
    }
    std::mem::forget(tray);
}
