//! Orbiobot Desktop shell.
//!
//! Phase 3 starts here: load the device key from the OS keychain, pair this
//! computer with a one-time dashboard code, then show every platform
//! connection on the device. Platform credential flows come next.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    Context, ElementId, Entity, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div, img, point, px,
};
use orbiobot_client::{
    ClaimResponse, ClientError, ConnectionInfo, ConnectionStatus, DeviceClient, DeviceIdentity,
    StatusResponse,
};
use orbiobot_platform::PlatformError;
use orbiobot_platform::fansly::FanslyClient;
use orbiobot_platform::onlyfans::{OnlyFansClient, OnlyFansSession};
use orbiobot_platform::sync::{Capabilities, SyncRequest, new_snapshot_id};

use crate::autostart;
use crate::config::{self, AppConfig};
use crate::secrets::{self, SecretStore};
use crate::text_input::TextInput;
use crate::theme::{self, text};
use crate::tray::{self, Tone};
use crate::update::{self, UpdateInfo};

gpui::actions!(orbiobot, [SubmitPairing]);

static TRAY_HINT: AtomicBool = AtomicBool::new(false);
static TRAY_HINT_SHOWN: AtomicBool = AtomicBool::new(false);

/// Queue the one-time explanation shown after the window is hidden to the
/// tray. The next render puts it in the status notice.
pub(crate) fn queue_tray_hint() {
    if !TRAY_HINT_SHOWN.swap(true, Ordering::SeqCst) {
        TRAY_HINT.store(true, Ordering::SeqCst);
    }
}

fn take_tray_hint() -> bool {
    TRAY_HINT.swap(false, Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Welcome,
    GetCode,
    Pair,
    Status,
    ChoosePlatform,
    ConnectFansly,
    ConnectOnlyFans,
    Settings,
}

pub struct RootView {
    icon: Arc<gpui::Image>,
    screen: Screen,
    text_input: Entity<TextInput>,
    fansly_input: Entity<TextInput>,
    onlyfans_input: Entity<TextInput>,
    config: AppConfig,
    identity: DeviceIdentity,
    status: Option<StatusResponse>,
    busy: bool,
    notice: Option<String>,
    needs_status: bool,
    needs_fansly_focus: bool,
    needs_onlyfans_focus: bool,
    pending_notice: Option<String>,
    sync_loop_started: bool,
    demo: bool,
    sync_interval: Arc<AtomicU64>,
    update: Option<UpdateInfo>,
    update_checked: bool,
    update_loop_started: bool,
    last_manual_sync: Option<Instant>,
    show_onlyfans_help: bool,
    scroll_handle: ScrollHandle,
    last_screen: Screen,
}

impl RootView {
    pub fn new(
        config: AppConfig,
        identity: DeviceIdentity,
        text_input: Entity<TextInput>,
        fansly_input: Entity<TextInput>,
        onlyfans_input: Entity<TextInput>,
        demo: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let icon = Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../assets/icon.png").to_vec(),
        ));
        let mut screen_override = None;
        #[cfg(debug_assertions)]
        if let Ok(value) = std::env::var("ORBIOBOT_START_SCREEN") {
            screen_override = match value.as_str() {
                "welcome" => Some(Screen::Welcome),
                "get-code" => Some(Screen::GetCode),
                "pair" => Some(Screen::Pair),
                "status" => Some(Screen::Status),
                "settings" => Some(Screen::Settings),
                "connect-fansly" => Some(Screen::ConnectFansly),
                "connect-onlyfans" => Some(Screen::ConnectOnlyFans),
                _ => None,
            };
        }
        let (screen, config, status) = if demo {
            let mut config = config;
            config.device_id = Some("demo-device".into());
            config.fansly_username = Some("demo_creator".into());
            config.onlyfans_username = Some("demo_creator_of".into());
            (Screen::Status, config, Some(demo_status()))
        } else {
            (
                if config.device_id.is_some() {
                    Screen::Status
                } else {
                    Screen::Welcome
                },
                config,
                None,
            )
        };
        text_input.update(cx, |input, cx| {
            if demo {
                input.set_content("DEMO-CODE", cx);
            }
        });
        fansly_input.update(cx, |input, cx| {
            if demo {
                input.set_content("https://fansly.com/creator/management/demo", cx);
            }
        });
        onlyfans_input.update(cx, |input, cx| {
            if demo {
                input.set_content("curl 'https://onlyfans.com/api2/v2/users/me' -H 'cookie: demo' -H 'user-id: 1'", cx);
            }
        });
        let sync_interval = Arc::new(AtomicU64::new(config.interval_minutes() as u64));
        let screen = screen_override.unwrap_or(screen);
        Self {
            icon,
            screen,
            text_input,
            fansly_input,
            onlyfans_input,
            config,
            identity,
            status,
            busy: false,
            notice: demo.then(|| {
                "Demo mode. Nothing is sent to Orbiobot, Fansly or OnlyFans; every action is simulated."
                    .to_string()
            }),
            needs_status: !demo && screen == Screen::Status,
            needs_fansly_focus: false,
            needs_onlyfans_focus: false,
            pending_notice: None,
            sync_loop_started: demo,
            demo,
            sync_interval,
            update: None,
            update_checked: demo,
            update_loop_started: false,
            last_manual_sync: None,
            show_onlyfans_help: false,
            scroll_handle: ScrollHandle::new(),
            last_screen: screen,
        }
    }

    fn header(&self) -> impl IntoElement {
        let (dot, label) = self.status_label();
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        img(gpui::ImageSource::Image(self.icon.clone()))
                            .w(px(26.0))
                            .h(px(26.0)),
                    )
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::TEXT)
                            .child("orbiobot"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(self.demo.then(|| {
                        div()
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .border_1()
                            .border_color(theme::BRAND_STRONG)
                            .bg(theme::SURFACE)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::BRAND_SOFT)
                            .child("DEMO")
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .border_1()
                            .border_color(theme::BORDER)
                            .bg(theme::SURFACE)
                            .text_size(text::SMALL)
                            .text_color(theme::MUTED)
                            .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(dot))
                            .child(label),
                    ),
            )
    }

    fn status_label(&self) -> (gpui::Hsla, &'static str) {
        if self.busy {
            return (theme::BRAND, "Working");
        }
        if matches!(
            self.screen,
            Screen::Pair
                | Screen::Welcome
                | Screen::GetCode
                | Screen::ChoosePlatform
                | Screen::ConnectFansly
        ) {
            return (theme::MUTED_DIM, "Setup");
        }
        match &self.status {
            Some(status) if status.revoked => (theme::MUTED_DIM, "Paused"),
            Some(status) if status.connections.is_empty() => (theme::MUTED_DIM, "Setup"),
            Some(status)
                if status
                    .connections
                    .iter()
                    .all(|connection| connection.info.sync_enabled) =>
            {
                (theme::SUCCESS, "Synced")
            }
            Some(_) => (theme::WARNING, "Needs attention"),
            None => (theme::MUTED_DIM, "Connecting"),
        }
    }

    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::BRAND_SOFT)
                    .child("STEP 1 OF 3"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child("Connect your creator account"),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("Sync followers and subscribers to Discord without giving Orbiobot your Fansly or OnlyFans login."),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("get-started")))
                    .mt_7()
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(theme::BRAND_STRONG)
                    .text_size(text::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::WHITE)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.screen = Screen::GetCode;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child("Get started"),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("have-code")))
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::BRAND_SOFT)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.screen = Screen::Pair;
                        this.notice = None;
                        cx.notify();
                        let handle = this.text_input.read(cx).focus_handle(cx);
                        window.focus(&handle);
                    }))
                    .child("I already have a pairing code"),
            )
            .child(
                div()
                    .mt_5()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .child("Your session stays on this computer."),
            )
    }

    fn get_code(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let devices = devices_url(&self.config);
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::BRAND_SOFT)
                    .child("STEP 2 OF 3"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child("Get a pairing code"),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("Open Orbiobot in your browser, go to Settings, then Devices, and generate a code for this computer."),
            )
            .child(
                div()
                    .mt_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(Self::button(
                        "Open Orbiobot settings",
                        "open-devices",
                        cx,
                        move |_, cx| cx.open_url(&devices),
                    ))
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from("have-code-now")))
                            .h(px(40.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme::BORDER_STRONG)
                            .bg(theme::SURFACE)
                            .text_size(text::BODY)
                            .text_color(theme::TEXT)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.screen = Screen::Pair;
                                this.notice = None;
                                cx.notify();
                                let handle = this.text_input.read(cx).focus_handle(cx);
                                window.focus(&handle);
                            }))
                            .child("I have my code"),
                    ),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("get-code-back")))
                    .mt_4()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.screen = Screen::Welcome;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child("Back"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .child("Keep this window open. The code expires after 10 minutes."),
            )
    }

    fn pair(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::BRAND_SOFT)
                    .child("STEP 2 OF 3"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child("Enter your pairing code"),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("Open Orbiobot in your browser, go to Settings, then Devices, and copy the code shown there."),
            )
            .child(
                div()
                    .mt_6()
                    .text_size(text::LABEL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::MUTED)
                    .child("Pairing code"),
            )
            .child(div().mt_2().child(self.text_input.clone()))
            .child(
                div()
                    .mt_2()
                    .text_size(text::LABEL)
                    .text_color(theme::MUTED_DIM)
                    .child("Paste the code from your dashboard. It expires after 10 minutes."),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("pair-computer")))
                    .mt_5()
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(if self.busy {
                        theme::SURFACE
                    } else {
                        theme::BRAND_STRONG
                    })
                    .text_size(text::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::WHITE)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| this.pair_clicked(cx)))
                    .child(if self.busy {
                        "Pairing..."
                    } else {
                        "Pair computer"
                    }),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("pair-back")))
                    .mt_4()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.screen = Screen::Welcome;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child("Back"),
            )
            .children(self.notice_view())
            .child(
                div()
                    .mt_4()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .child("Your Fansly or OnlyFans session stays on this computer."),
            )
    }

    fn choose_platform(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::BRAND_SOFT)
                    .child("ADD ACCOUNT"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child("What do you want to connect?"),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("This computer is already paired. Adding the other platform reuses the same device."),
            )
            .child(
                div()
                    .mt_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(Self::button("Fansly", "choose-fansly", cx, |this, cx| {
                        this.screen = Screen::ConnectFansly;
                        this.needs_fansly_focus = true;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child(Self::button("OnlyFans", "choose-onlyfans", cx, |this, cx| {
                        this.screen = Screen::ConnectOnlyFans;
                        this.needs_onlyfans_focus = true;
                        this.notice = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("choose-back")))
                    .mt_4()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.screen = Screen::Status;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child("Back"),
            )
            .children(self.notice_view())
    }

    fn progress_panel(&self, steps: &[&'static str]) -> impl IntoElement {
        let mut panel = div()
            .mt_4()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::TEXT)
                    .child("Syncing"),
            );
        for step in steps {
            panel = panel.child(
                div()
                    .mt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED)
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(theme::BRAND))
                    .child(*step),
            );
        }
        panel
    }

    fn settings_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let device_id = self
            .config
            .device_id
            .clone()
            .unwrap_or_else(|| "Not paired".to_string());
        let api = self.config.api_base_url.clone();
        let interval = self.config.sync_interval_minutes;
        let mut column =
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(560.0))
                .child(
                    div()
                        .text_size(text::TITLE)
                        .font_weight(FontWeight::BOLD)
                        .child("Settings"),
                )
                .child(
                    div()
                        .mt_2()
                        .text_size(text::BODY)
                        .text_color(theme::MUTED)
                        .child("Short settings. Advanced details stay collapsed below."),
                )
                .child(Self::toggle_row(
                    "Start at login",
                    "Opens Orbiobot when you sign in.",
                    self.config.start_at_login,
                    "toggle-login",
                    cx,
                    |view, cx| {
                        if view.demo {
                            view.notice = Some("Start at login is disabled in demo mode.".into());
                            cx.notify();
                            return;
                        }
                        let next = !view.config.start_at_login;
                        match autostart::set_enabled(next) {
                            Ok(()) => {
                                view.config.start_at_login = next;
                                let _ = config::save(&view.config);
                                view.notice = Some(if next {
                                    "Orbiobot will start at login.".into()
                                } else {
                                    "Orbiobot will not start at login.".into()
                                });
                            }
                            Err(error) => view.notice = Some(error),
                        }
                        cx.notify();
                    },
                ))
                .child(
                    div()
                        .mt_4()
                        .p_5()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme::BORDER)
                        .bg(theme::SURFACE)
                        .child(
                            div()
                                .text_size(text::BODY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::TEXT)
                                .child("Sync every"),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_size(text::SMALL)
                                .text_color(theme::MUTED)
                                .child("Background sync interval. Manual Sync now still works."),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_size(text::SMALL)
                                .text_color(theme::MUTED_DIM)
                                .child(format!("Current: {interval} minutes")),
                        )
                        .child(div().mt_3().flex().gap_2().children(
                            [10u32, 15, 30].into_iter().map(|minutes| {
                                let label = match minutes {
                                    10 => "10 min",
                                    15 => "15 min",
                                    _ => "30 min",
                                };
                                let id = match minutes {
                                    10 => "interval-10",
                                    15 => "interval-15",
                                    _ => "interval-30",
                                };
                                Self::button(label, id, cx, move |view, cx| {
                                    view.config.sync_interval_minutes = minutes;
                                    view.sync_interval.store(minutes as u64, Ordering::Relaxed);
                                    let _ = config::save(&view.config);
                                    view.notice = Some(format!("Syncing every {minutes} minutes."));
                                    cx.notify();
                                })
                                .into_any_element()
                            }),
                        )),
                )
                .child(Self::toggle_row(
                    "Notify me when sync fails",
                    "Sends a desktop notification when a platform needs reconnecting.",
                    self.config.notify_on_failure,
                    "toggle-notify",
                    cx,
                    |view, cx| {
                        view.config.notify_on_failure = !view.config.notify_on_failure;
                        let _ = config::save(&view.config);
                        view.notice = Some(if view.config.notify_on_failure {
                            "Failure notifications on.".into()
                        } else {
                            "Failure notifications off.".into()
                        });
                        cx.notify();
                    },
                ))
                .child(Self::toggle_row(
                    "Check for updates",
                    "Checks GitHub releases on launch and every 24 hours.",
                    self.config.check_for_updates,
                    "toggle-updates",
                    cx,
                    |view, cx| {
                        view.config.check_for_updates = !view.config.check_for_updates;
                        view.update_checked = !view.config.check_for_updates;
                        let _ = config::save(&view.config);
                        view.notice = Some(if view.config.check_for_updates {
                            "Update checks on.".into()
                        } else {
                            "Update checks off.".into()
                        });
                        cx.notify();
                    },
                ))
                .child(
                    div()
                        .mt_4()
                        .p_5()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme::BORDER)
                        .bg(theme::SURFACE)
                        .child(
                            div()
                                .text_size(text::BODY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::TEXT)
                                .child("Advanced"),
                        )
                        .child(detail_row("API base URL", &api))
                        .child(detail_row("Device ID", &device_id))
                        .child(detail_row("App version", crate::version::VERSION))
                        .child(detail_row(
                            "OnlyFans rules",
                            orbiobot_platform::onlyfans::sign::RULES_VERSION,
                        ))
                        .child(
                            div()
                                .mt_3()
                                .flex()
                                .gap_3()
                                .child(Self::button("Copy device ID", "copy-device", cx, {
                                    let device = device_id.clone();
                                    move |view, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            device.clone(),
                                        ));
                                        view.notice = Some("Device ID copied.".into());
                                        cx.notify();
                                    }
                                }))
                                .child(Self::button(
                                    "Check for updates",
                                    "check-updates",
                                    cx,
                                    |view, cx| {
                                        view.update_checked = true;
                                        view.check_for_update(cx, true);
                                    },
                                )),
                        ),
                )
                .child(
                    div()
                        .mt_4()
                        .flex()
                        .gap_3()
                        .child(Self::button(
                            "Open log folder",
                            "open-logs",
                            cx,
                            |view, cx| {
                                let dir = config::log_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                if let Err(error) = open_folder(&dir) {
                                    view.notice =
                                        Some(format!("Could not open the log folder: {error}"));
                                } else {
                                    view.notice = Some("Opened the log folder.".into());
                                }
                                cx.notify();
                            },
                        ))
                        .child(Self::button("Back", "settings-back", cx, |view, cx| {
                            view.screen = Screen::Status;
                            view.notice = None;
                            cx.notify();
                        })),
                );

        if self.config.device_id.is_some() {
            column = column.child(
                div()
                    .mt_4()
                    .p_5()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme::WARNING)
                    .bg(theme::SURFACE)
                    .child(
                        div()
                            .text_size(text::BODY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::WARNING)
                            .child("Disconnect this computer"),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(text::SMALL)
                            .text_color(theme::MUTED)
                            .child(
                                "Stops syncing from this computer. Discord roles stay as they are.",
                            ),
                    )
                    .child(Self::button(
                        "Disconnect",
                        "disconnect-device",
                        cx,
                        |view, cx| view.disconnect_device(cx),
                    )),
            );
        }

        column.children(self.notice_view())
    }

    fn toggle_row(
        title: &'static str,
        help: &'static str,
        value: bool,
        id: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .mt_4()
            .p_5()
            .rounded_lg()
            .border_1()
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _event, _window, cx| action(this, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(text::BODY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::TEXT)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .mt_1()
                                    .text_size(text::SMALL)
                                    .text_color(theme::MUTED)
                                    .child(help),
                            ),
                    )
                    .child({
                        let track = div()
                            .w(px(38.0))
                            .h(px(22.0))
                            .rounded_full()
                            .px(px(3.0))
                            .flex()
                            .items_center()
                            .bg(if value {
                                theme::BRAND_STRONG
                            } else {
                                theme::BORDER_STRONG
                            });
                        let track = if value {
                            track.justify_end()
                        } else {
                            track.justify_start()
                        };
                        track.child(
                            div()
                                .w(px(16.0))
                                .h(px(16.0))
                                .rounded_full()
                                .bg(theme::WHITE),
                        )
                    }),
            )
    }

    fn disconnect_device(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            self.config.device_id = None;
            self.screen = Screen::Welcome;
            self.notice = Some("Demo: this computer was disconnected.".into());
            cx.notify();
            return;
        }
        let Some(device_id) = self.config.device_id.clone() else {
            return;
        };
        self.busy = true;
        self.notice = Some("Disconnecting this computer...".into());
        cx.notify();
        let base = self.config.api_base_url.clone();
        let identity = self.identity.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = DeviceClient::new(base, identity, Some(device_id))?;
                    client.unlink(None)
                })
                .await;
            this.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(()) => {
                        view.config.device_id = None;
                        view.config.fansly_username = None;
                        view.config.onlyfans_username = None;
                        view.config.fansly_last_error = None;
                        view.config.onlyfans_last_error = None;
                        let _ = config::save(&view.config);
                        let mut store = secrets::KeyringStore::default();
                        store.delete(secrets::FANSLY_SESSION);
                        store.delete(secrets::ONLYFANS_SESSION);
                        store.delete(secrets::DEVICE_PRIVATE_KEY);
                        view.screen = Screen::Welcome;
                        view.notice =
                            Some("This computer is disconnected. Roles stay as they are.".into());
                    }
                    Err(error) => {
                        view.notice = Some(friendly_error(&error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn check_for_update(&mut self, cx: &mut Context<Self>, manual: bool) {
        if self.demo {
            return;
        }
        let etag = self.config.update_etag.clone();
        let current = crate::version::VERSION.to_string();
        if manual {
            self.notice = Some("Checking for updates...".into());
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::fetch_latest(&current, false, etag.as_deref()) })
                .await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(outcome) => {
                        view.config.update_etag = outcome.etag;
                        view.config.last_update_check = unix_now();
                        let _ = config::save(&view.config);
                        if let Some(info) = outcome.update {
                            let ignored = view.config.ignored_update_version.as_deref()
                                == Some(info.version.as_str())
                                || view.config.dismissed_update_version.as_deref()
                                    == Some(info.version.as_str());
                            if !ignored {
                                if view.config.last_notified_version.as_deref()
                                    != Some(info.version.as_str())
                                {
                                    system_notify(
                                        "Orbiobot Desktop update",
                                        &format!("Version {} is available.", info.version),
                                    );
                                    view.config.last_notified_version = Some(info.version.clone());
                                    let _ = config::save(&view.config);
                                }
                                view.update = Some(info);
                                view.notice = None;
                            } else if manual {
                                view.notice =
                                    Some("A newer version is available but ignored.".into());
                            }
                        } else if manual {
                            view.notice = Some("You're up to date.".into());
                        }
                    }
                    Err(_) => {
                        view.config.last_update_check = unix_now();
                        let _ = config::save(&view.config);
                        if manual {
                            view.notice = Some("Couldn't check for updates right now.".into());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn update_banner(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let info = self.update.as_ref()?;
        let url = info
            .download_url
            .clone()
            .unwrap_or_else(|| info.url.clone());
        let download_label = if info.download_url.is_some() {
            "Download update"
        } else {
            "Open release page"
        };
        let version = info.version.clone();
        Some(
            div()
                .mt_3()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(theme::BRAND_STRONG)
                .bg(theme::SURFACE)
                .child(
                    div()
                        .text_size(text::BODY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::TEXT)
                        .child(format!("Version {version} is available")),
                )
                .child(
                    div()
                        .mt_2()
                        .flex()
                        .gap_3()
                        .child(Self::button(
                            download_label,
                            "open-release",
                            cx,
                            move |_, cx| {
                                cx.open_url(&url);
                            },
                        ))
                        .child(Self::button(
                            "Ignore this version",
                            "ignore-release",
                            cx,
                            move |this, cx| {
                                this.config.ignored_update_version = Some(version.clone());
                                let _ = config::save(&this.config);
                                this.update = None;
                                cx.notify();
                            },
                        )),
                )
                .into_any_element(),
        )
    }

    fn connect_fansly_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let management = "https://fansly.com/creator/management".to_string();
        let reconnect =
            self.config.fansly_username.is_some() || self.config.fansly_last_error.is_some();
        let title = if reconnect {
            "Reconnect Fansly"
        } else {
            "Connect Fansly"
        };
        let action = if reconnect {
            "Reconnect Fansly"
        } else {
            "Connect Fansly"
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::BRAND_SOFT)
                    .child("CONNECT FANSLY"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("Your Fansly session stays on this computer. Orbiobot receives follower and subscriber IDs only."),
            )
            .child(
                div()
                    .mt_5()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme::BORDER)
                    .bg(theme::SURFACE)
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED)
                    .child("1. Open the Fansly Management Sessions page.")
                    .child(div().mt_2().child("2. Create a session and uncheck every permission."))
                    .child(div().mt_2().child("3. Copy the claim link it creates (fansly.com/managementsession/claim/...) and paste it below.")),
            )
            .child(
                div()
                    .mt_3()
                    .child(Self::button(
                        "Open Fansly",
                        "open-fansly",
                        cx,
                        move |_, cx| cx.open_url(&management),
                    )),
            )
            .child(
                div()
                    .mt_5()
                    .text_size(text::LABEL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::MUTED)
                    .child("Management session link or token"),
            )
            .child(div().mt_2().child(self.fansly_input.clone()))
            .child(
                div()
                    .mt_2()
                    .text_size(text::LABEL)
                    .text_color(theme::MUTED_DIM)
                    .child("The link is used once. The session is stored in your secure keychain."),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("connect-fansly")))
                    .mt_5()
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(if self.busy {
                        theme::SURFACE
                    } else {
                        theme::BRAND_STRONG
                    })
                    .text_size(text::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::WHITE)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| this.connect_fansly(cx)))
                    .child(if self.busy {
                        "Connecting..."
                    } else {
                        action
                    }),
            )
            .children(self.busy.then(|| {
                self.progress_panel(&[
                    "Checking account",
                    "Reading followers",
                    "Reading subscribers",
                    "Saving to Orbiobot",
                ])
                .into_any_element()
            }))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("fansly-back")))
                    .mt_4()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.screen = Screen::ChoosePlatform;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child("Back"),
            )
            .children(self.notice_view())
    }

    fn connect_onlyfans_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let site = "https://onlyfans.com".to_string();
        let reconnect =
            self.config.onlyfans_username.is_some() || self.config.onlyfans_last_error.is_some();
        let title = if reconnect {
            "Reconnect OnlyFans"
        } else {
            "Connect OnlyFans"
        };
        let action = if reconnect {
            "Reconnect OnlyFans"
        } else {
            "Connect OnlyFans"
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(520.0))
            .child(
                div()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::BRAND_SOFT)
                    .child("CONNECT ONLYFANS"),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(
                div()
                    .mt_3()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("Use your creator account, not a fan account. The session stays on this computer and is never sent to Orbiobot."),
            )
            .child(
                div()
                    .mt_5()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme::BORDER)
                    .bg(theme::SURFACE)
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED)
                    .child("1. Open OnlyFans, log in, and press F12.")
                    .child(div().mt_2().child("2. Open Network, reload the page, and find the request named me."))
                    .child(div().mt_2().child("3. Right-click it, choose Copy, then Copy as cURL."))
                    .child(div().mt_2().child("4. Paste the whole command below.")),
            )
            .child(
                div()
                    .mt_3()
                    .child(Self::button("Open OnlyFans", "open-onlyfans", cx, move |_, cx| {
                        cx.open_url(&site)
                    })),
            )
            .child(
                div()
                    .mt_5()
                    .text_size(text::LABEL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::MUTED)
                    .child("Paste the me request as cURL"),
            )
            .child(div().mt_2().child(self.onlyfans_input.clone()))
            .child(
                div()
                    .mt_2()
                    .text_size(text::LABEL)
                    .text_color(theme::MUTED_DIM)
                    .child("Do not log out of OnlyFans after connecting. Logging out can invalidate the session."),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("connect-onlyfans")))
                    .mt_5()
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(if self.busy {
                        theme::SURFACE
                    } else {
                        theme::BRAND_STRONG
                    })
                    .text_size(text::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::WHITE)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| this.connect_onlyfans(cx)))
                    .child(if self.busy {
                        "Connecting..."
                    } else {
                        action
                    }),
            )
            .children(self.busy.then(|| {
                self.progress_panel(&["Checking account", "Reading subscribers", "Saving to Orbiobot"])
                    .into_any_element()
            }))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("onlyfans-help")))
                    .mt_3()
                    .text_size(text::SMALL)
                    .text_color(theme::BRAND_SOFT)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.show_onlyfans_help = !this.show_onlyfans_help;
                        cx.notify();
                    }))
                    .child(if self.show_onlyfans_help {
                        "Hide detailed steps"
                    } else {
                        "Show me how"
                    }),
            )
            .children(self.show_onlyfans_help.then(|| {
                div()
                    .mt_2()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme::BORDER)
                    .bg(theme::BG)
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED)
                    .child("Open DevTools with F12 or right-click Inspect. In Network, choose Fetch/XHR, reload the page, and look for a request named me.")
                    .child(div().mt_2().child("Right-click that request, choose Copy, then Copy as cURL. Paste the whole command above."))
                    .child(div().mt_2().child("Chrome, Edge, Firefox and Brave all include this option. Do not remove headers from the copied command."))
                    .into_any_element()
            }))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("onlyfans-back")))
                    .mt_4()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.screen = Screen::ChoosePlatform;
                        this.notice = None;
                        cx.notify();
                    }))
                    .child("Back"),
            )
            .children(self.notice_view())
    }

    fn tray_tone(&self) -> Tone {
        if self.demo {
            return Tone::Muted;
        }
        let Some(status) = &self.status else {
            return Tone::Muted;
        };
        if status.revoked {
            return Tone::Alert;
        }
        if status.connections.is_empty() {
            return Tone::Muted;
        }
        let (healthy, broken) = self.connection_health(status);
        if broken == 0 {
            Tone::Ok
        } else if healthy == 0 {
            Tone::Alert
        } else {
            Tone::Warn
        }
    }

    fn tray_status_text(&self) -> String {
        if self.demo {
            return "Orbiobot Desktop - demo mode".to_string();
        }
        let Some(status) = &self.status else {
            return "Orbiobot Desktop - not connected".to_string();
        };
        if status.revoked {
            return "Orbiobot Desktop - this computer was disconnected".to_string();
        }
        if status.connections.is_empty() {
            return "Orbiobot Desktop - no accounts connected".to_string();
        }
        let broken = self.broken_platforms(status);
        if broken.is_empty() {
            "Orbiobot Desktop - synced".to_string()
        } else if broken.len() == 1 {
            format!("Orbiobot Desktop - {} needs reconnecting", broken[0])
        } else {
            format!(
                "Orbiobot Desktop - {} need reconnecting",
                broken.join(" and ")
            )
        }
    }

    fn connection_health(&self, status: &StatusResponse) -> (usize, usize) {
        let mut healthy = 0;
        let mut broken = 0;
        for connection in &status.connections {
            let config_error = if connection.info.platform == "fansly" {
                self.config.fansly_last_error.is_some()
            } else {
                self.config.onlyfans_last_error.is_some()
            };
            if !connection.info.sync_enabled || connection.info.last_error.is_some() || config_error
            {
                broken += 1;
            } else {
                healthy += 1;
            }
        }
        (healthy, broken)
    }

    fn broken_platforms(&self, status: &StatusResponse) -> Vec<&'static str> {
        let mut broken = Vec::new();
        for connection in &status.connections {
            let config_error = if connection.info.platform == "fansly" {
                self.config.fansly_last_error.is_some()
            } else {
                self.config.onlyfans_last_error.is_some()
            };
            if connection.info.sync_enabled && connection.info.last_error.is_none() && !config_error
            {
                continue;
            }
            if connection.info.platform == "fansly" {
                broken.push("Fansly");
            } else {
                broken.push("OnlyFans");
            }
        }
        broken
    }

    fn status_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut column = div().flex().flex_col().w_full().max_w(px(560.0));
        column = column.child(
            div()
                .text_size(text::TITLE)
                .font_weight(FontWeight::BOLD)
                .child("This computer"),
        );
        column = column.child(
            div()
                .mt_2()
                .text_size(text::BODY)
                .text_color(theme::MUTED)
                .child("One pairing covers this whole computer. Add Fansly, OnlyFans or both from this app."),
        );

        if let Some(status) = &self.status {
            if status.connections.is_empty() {
                column = column.child(
                    div()
                        .mt_6()
                        .p_5()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme::BORDER)
                        .bg(theme::SURFACE)
                        .child(
                            div()
                                .text_size(text::BODY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::TEXT)
                                .child("No accounts connected yet"),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_size(text::SMALL)
                                .text_color(theme::MUTED)
                                .child("Pairing is complete. Connect Fansly to start syncing followers and subscribers."),
                        ),
                );
            } else {
                for connection in &status.connections {
                    let platform = if connection.info.platform == "onlyfans" {
                        "OnlyFans"
                    } else {
                        "Fansly"
                    };
                    let handle = connection
                        .info
                        .creator_username
                        .as_deref()
                        .map(|name| format!("@{name}"))
                        .unwrap_or_else(|| "Connected".to_string());
                    let last_sync = ago(connection.info.last_sync_at);
                    let config_error = if connection.info.platform == "fansly" {
                        self.config.fansly_last_error.clone()
                    } else {
                        self.config.onlyfans_last_error.clone()
                    };
                    let needs_reconnect = !connection.info.sync_enabled
                        || connection.info.last_error.is_some()
                        || config_error.is_some();
                    let is_fansly = connection.info.platform == "fansly";
                    let reconnect_id = if is_fansly {
                        "reconnect-fansly"
                    } else {
                        "reconnect-onlyfans"
                    };
                    let error_text = connection
                        .info
                        .last_error
                        .clone()
                        .or(config_error)
                        .unwrap_or_else(|| "The platform session needs to be renewed.".to_string());
                    let state = if needs_reconnect {
                        "Needs attention"
                    } else {
                        "Synced"
                    };
                    column = column.child(
                        div()
                            .mt_4()
                            .p_5()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme::BORDER)
                            .bg(theme::SURFACE)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(text::BODY)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::TEXT)
                                                    .child(platform),
                                            )
                                            .child(
                                                div()
                                                    .mt_1()
                                                    .text_size(text::SMALL)
                                                    .text_color(theme::MUTED)
                                                    .child(handle),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(text::SMALL)
                                            .text_color(theme::MUTED_DIM)
                                            .child(state),
                                    ),
                            )
                            .child(
                                div()
                                    .mt_3()
                                    .text_size(text::SMALL)
                                    .text_color(theme::MUTED)
                                    .child(format!(
                                        "{} followers · {} subscribers · {} tiers",
                                        connection.follows,
                                        connection.subscriptions,
                                        connection.tiers
                                    )),
                            )
                            .child(
                                div()
                                    .mt_1()
                                    .text_size(text::SMALL)
                                    .text_color(theme::MUTED_DIM)
                                    .child(format!("Last sync {last_sync}")),
                            )
                            .children(needs_reconnect.then(|| {
                                div()
                                    .mt_3()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(theme::WARNING)
                                    .bg(theme::SURFACE)
                                    .p_3()
                                    .text_size(text::SMALL)
                                    .text_color(theme::WARNING)
                                    .child(error_text)
                                    .child(div().mt_2().child(Self::button(
                                        if is_fansly {
                                            "Reconnect Fansly"
                                        } else {
                                            "Reconnect OnlyFans"
                                        },
                                        reconnect_id,
                                        cx,
                                        move |this, cx| {
                                            if is_fansly {
                                                this.screen = Screen::ConnectFansly;
                                                this.needs_fansly_focus = true;
                                            } else {
                                                this.screen = Screen::ConnectOnlyFans;
                                                this.needs_onlyfans_focus = true;
                                            }
                                            this.notice = None;
                                            cx.notify();
                                        },
                                    )))
                                    .into_any_element()
                            })),
                    );
                }
            }
        } else if self.busy {
            column = column.child(
                div()
                    .mt_6()
                    .text_size(text::BODY)
                    .text_color(theme::MUTED)
                    .child("Checking Orbiobot..."),
            );
        }

        let dashboard = dashboard_url(&self.config);
        column
            .children(self.notice_view())
            .child(
                div()
                    .mt_6()
                    .flex()
                    .gap_3()
                    .child(Self::button("Sync now", "sync-now", cx, |this, cx| {
                        this.sync_now(cx, false)
                    }))
                    .child(Self::button("Refresh", "refresh", cx, |this, cx| {
                        this.refresh_status(cx)
                    }))
                    .child(Self::button(
                        "Open dashboard",
                        "open-dashboard",
                        cx,
                        move |_, cx| {
                            cx.open_url(&dashboard);
                        },
                    )),
            )
            .child(
                div()
                    .mt_4()
                    .flex()
                    .gap_3()
                    .child(Self::button(
                        "Add account",
                        "add-account",
                        cx,
                        |this, cx| {
                            this.screen = Screen::ChoosePlatform;
                            this.notice = None;
                            cx.notify();
                        },
                    ))
                    .child(Self::button("Quit", "quit", cx, |_, cx| cx.quit())),
            )
            .children(self.demo.then(|| {
                div()
                    .mt_4()
                    .flex()
                    .gap_3()
                    .child(Self::button(
                        "Simulate expiry",
                        "demo-expiry",
                        cx,
                        |this, cx| this.demo_expire(cx),
                    ))
                    .child(Self::button("Start over", "demo-reset", cx, |this, cx| {
                        this.screen = Screen::Welcome;
                        this.notice = Some("Demo reset. Walk through the first-run flow.".into());
                        cx.notify();
                    }))
                    .into_any_element()
            }))
    }

    fn button(
        label: &'static str,
        id: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .h(px(40.0))
            .px_4()
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .border_1()
            .border_color(theme::BORDER_STRONG)
            .bg(theme::SURFACE)
            .text_size(text::BODY)
            .text_color(theme::TEXT)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _event, _window, cx| {
                action(this, cx);
            }))
            .child(label)
    }

    fn notice_view(&self) -> Option<gpui::AnyElement> {
        self.notice.as_ref().map(|notice| {
            div()
                .mt_3()
                .px_3()
                .py_2()
                .rounded_lg()
                .border_1()
                .border_color(theme::BRAND_STRONG)
                .bg(theme::SURFACE)
                .text_size(text::LABEL)
                .text_color(theme::BRAND_SOFT)
                .child(notice.clone())
                .into_any_element()
        })
    }

    fn demo_pair(&mut self, cx: &mut Context<Self>) {
        self.config.device_id = Some("demo-device".into());
        self.status = Some(demo_status());
        self.screen = Screen::Status;
        self.notice = Some(
            "Demo pairing complete. Fansly and OnlyFans are simulated on this computer.".into(),
        );
        cx.notify();
    }

    fn demo_connect_fansly(&mut self, cx: &mut Context<Self>) {
        if let Some(status) = &mut self.status {
            for connection in &mut status.connections {
                if connection.info.platform == "fansly" {
                    connection.info.sync_enabled = true;
                    connection.info.last_error = None;
                    connection.info.creator_username = Some("demo_creator".into());
                    connection.info.last_sync_at = unix_now();
                    connection.info.verified = true;
                    connection.follows = 1284;
                    connection.subscriptions = 312;
                    connection.tiers = 4;
                }
            }
        }
        self.config.fansly_username = Some("demo_creator".into());
        self.config.fansly_last_error = None;
        self.screen = Screen::Status;
        self.notice = Some(
            "Demo: Fansly connected and synced 1,284 followers, 312 subscribers, 4 tiers.".into(),
        );
        cx.notify();
    }

    fn demo_connect_onlyfans(&mut self, cx: &mut Context<Self>) {
        if let Some(status) = &mut self.status {
            for connection in &mut status.connections {
                if connection.info.platform == "onlyfans" {
                    connection.info.sync_enabled = true;
                    connection.info.last_error = None;
                    connection.info.creator_username = Some("demo_creator_of".into());
                    connection.info.last_sync_at = unix_now();
                    connection.info.verified = true;
                    connection.follows = 842;
                    connection.subscriptions = 97;
                    connection.tiers = 0;
                }
            }
        }
        self.config.onlyfans_username = Some("demo_creator_of".into());
        self.config.onlyfans_last_error = None;
        self.screen = Screen::Status;
        self.notice =
            Some("Demo: OnlyFans connected and synced 842 followers, 97 subscribers.".into());
        cx.notify();
    }

    fn demo_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(status) = &mut self.status {
            for connection in &mut status.connections {
                if connection.info.platform == "fansly" {
                    connection.follows += 3;
                    connection.subscriptions += 1;
                    connection.info.last_sync_at = unix_now();
                }
            }
        }
        self.notice = Some("Demo: Fansly synced just now.".into());
        cx.notify();
    }

    fn demo_expire(&mut self, cx: &mut Context<Self>) {
        if let Some(status) = &mut self.status {
            for connection in &mut status.connections {
                if connection.info.platform == "fansly" {
                    connection.info.sync_enabled = false;
                    connection.info.last_error = Some("Fansly session expired".into());
                }
            }
        }
        self.notice =
            Some("Demo: Fansly session expired. Use Reconnect Fansly to replace it.".into());
        cx.notify();
    }

    fn pair_clicked(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let code = self.text_input.read(cx).content().trim().to_string();
        if code.is_empty() {
            self.notice = Some("Enter the code from Orbiobot settings.".into());
            cx.notify();
            return;
        }
        if self.demo {
            self.demo_pair(cx);
            return;
        }
        self.busy = true;
        self.notice = Some("Pairing this computer...".into());
        cx.notify();

        let base = self.config.api_base_url.clone();
        let identity = self.identity.clone();
        let name = hostname();
        let os = std::env::consts::OS.to_string();
        let version = crate::version::VERSION.to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut client = DeviceClient::new(base, identity, None)?;
                    client.claim(&code, &name, &os, &version)
                })
                .await;
            this.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(claim) => view.paired(claim, cx),
                    Err(error) => {
                        view.notice = Some(friendly_error(&error));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn sync_now(&mut self, cx: &mut Context<Self>, silent: bool) {
        if self.busy {
            return;
        }
        if self.demo {
            self.demo_sync(cx);
            return;
        }
        let Some(device_id) = self.config.device_id.clone() else {
            if !silent {
                self.notice = Some("Pair this computer first.".into());
                cx.notify();
            }
            return;
        };
        let store = secrets::KeyringStore::default();
        let fansly = store.get(secrets::FANSLY_SESSION);
        let onlyfans = store.get(secrets::ONLYFANS_SESSION);
        if fansly.is_none() && onlyfans.is_none() {
            if !silent {
                self.notice = Some("Connect Fansly or OnlyFans first.".into());
                cx.notify();
            }
            return;
        }
        if !silent {
            if let Some(last) = self.last_manual_sync
                && last.elapsed() < Duration::from_secs(120)
            {
                self.notice = Some("Wait a minute before syncing again.".into());
                cx.notify();
                return;
            }
            self.last_manual_sync = Some(Instant::now());
        }
        self.busy = true;
        if !silent {
            self.notice = Some("Syncing connected accounts...".into());
            cx.notify();
        }
        let base = self.config.api_base_url.clone();
        let identity = self.identity.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { sync_all_task(fansly, onlyfans, base, identity, device_id) })
                .await;
            this.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(report) => {
                        view.apply_sync_report(&report, silent, cx);
                    }
                    Err(message) => {
                        if !silent {
                            view.notice = Some(message);
                        }
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply_sync_report(&mut self, report: &SyncReport, silent: bool, cx: &mut Context<Self>) {
        let mut messages = Vec::new();
        let mut fansly_ok = false;
        let mut onlyfans_ok = false;
        for summary in &report.summaries {
            let name = if summary.platform == "onlyfans" {
                "OnlyFans"
            } else {
                "Fansly"
            };
            messages.push(format!(
                "{name} @{} - {} followers, {} subscribers, {} tiers",
                summary.username, summary.follows, summary.subscriptions, summary.tiers
            ));
            if summary.platform == "onlyfans" {
                onlyfans_ok = true;
            } else {
                fansly_ok = true;
            }
        }
        for (platform, error) in &report.errors {
            if platform == "fansly" {
                self.config.fansly_last_error = Some(error.clone());
            } else {
                self.config.onlyfans_last_error = Some(error.clone());
            }
            messages.push(error.clone());
        }
        if fansly_ok {
            self.config.fansly_last_error = None;
        }
        if onlyfans_ok {
            self.config.onlyfans_last_error = None;
        }
        let _ = config::save(&self.config);
        if self.config.notify_on_failure && !report.errors.is_empty() {
            let body = report
                .errors
                .iter()
                .map(|(_, error)| error.clone())
                .collect::<Vec<_>>()
                .join(" ");
            system_notify("Orbiobot needs attention", &body);
        }
        if !silent && !messages.is_empty() {
            self.pending_notice = Some(messages.join(" "));
        }
        self.refresh_status(cx);
    }

    fn connect_onlyfans(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let raw = self.onlyfans_input.read(cx).content().trim().to_string();
        if raw.is_empty() {
            self.notice = Some("Paste the OnlyFans me request as cURL first.".into());
            cx.notify();
            return;
        }
        if self.demo {
            self.demo_connect_onlyfans(cx);
            return;
        }
        let Some(device_id) = self.config.device_id.clone() else {
            self.screen = Screen::Welcome;
            self.notice = Some("Pair this computer before connecting OnlyFans.".into());
            cx.notify();
            return;
        };
        self.busy = true;
        self.notice = Some("Checking the OnlyFans session and syncing subscribers...".into());
        cx.notify();

        let base = self.config.api_base_url.clone();
        let identity = self.identity.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { connect_onlyfans_task(raw, base, identity, device_id) })
                .await;
            this.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(outcome) => {
                        view.config.onlyfans_username = Some(outcome.summary.username.clone());
                        view.config.onlyfans_last_error = None;
                        let _ = config::save(&view.config);
                        view.onlyfans_input.update(cx, |input, cx| input.reset(cx));
                        view.screen = Screen::Status;
                        view.needs_status = true;
                        let mut message = format!(
                            "Connected @{} - {} followers, {} subscribers.",
                            outcome.summary.username, outcome.summary.follows, outcome.summary.subscriptions
                        );
                        if !outcome.keychain_ok {
                            message.push_str(" The session could not be saved to the keychain; you may need to reconnect next time.");
                        }
                        view.pending_notice = Some(message);
                        view.notice = Some("Checking Orbiobot...".into());
                        cx.notify();
                        view.refresh_status(cx);
                    }
                    Err(message) => {
                        view.notice = Some(message);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn connect_fansly(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let raw = self.fansly_input.read(cx).content().trim().to_string();
        if raw.is_empty() {
            self.notice = Some("Paste the Fansly Management Session link first.".into());
            cx.notify();
            return;
        }
        if self.demo {
            self.demo_connect_fansly(cx);
            return;
        }
        let Some(device_id) = self.config.device_id.clone() else {
            self.screen = Screen::Welcome;
            self.notice = Some("Pair this computer before connecting Fansly.".into());
            cx.notify();
            return;
        };
        self.busy = true;
        self.notice = Some("Connecting Fansly and syncing followers...".into());
        cx.notify();

        let base = self.config.api_base_url.clone();
        let identity = self.identity.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { connect_fansly_task(raw, base, identity, device_id) })
                .await;
            this.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(outcome) => {
                        view.config.fansly_username = Some(outcome.summary.username.clone());
                        view.config.fansly_last_error = None;
                        let _ = config::save(&view.config);
                        view.fansly_input.update(cx, |input, cx| input.reset(cx));
                        view.screen = Screen::Status;
                        view.needs_status = true;
                        let mut message = format!(
                            "Connected @{} - {} followers, {} subscribers, {} tiers.",
                            outcome.summary.username, outcome.summary.follows,
                            outcome.summary.subscriptions, outcome.summary.tiers
                        );
                        if !outcome.keychain_ok {
                            message.push_str(" The session could not be saved to the keychain; you may need to reconnect next time.");
                        }
                        view.pending_notice = Some(message);
                        view.notice = Some("Checking Orbiobot...".into());
                        cx.notify();
                        view.refresh_status(cx);
                    }
                    Err(message) => {
                        view.notice = Some(message);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn paired(&mut self, claim: ClaimResponse, cx: &mut Context<Self>) {
        self.config.device_id = Some(claim.device_id.clone());
        if let Err(error) = config::save(&self.config) {
            self.notice = Some(format!(
                "Paired, but the device ID could not be saved: {error}"
            ));
        } else {
            self.notice = Some("Paired. Checking your connected accounts...".into());
        }
        self.text_input.update(cx, |input, cx| input.reset(cx));
        self.screen = Screen::Status;
        self.needs_status = true;
        cx.notify();
        self.refresh_status(cx);
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            self.busy = false;
            cx.notify();
            return;
        }
        let Some(device_id) = self.config.device_id.clone() else {
            self.screen = Screen::Welcome;
            cx.notify();
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice = Some("Checking Orbiobot...".into());
        cx.notify();

        let base = self.config.api_base_url.clone();
        let identity = self.identity.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = DeviceClient::new(base, identity, Some(device_id))?;
                    client.status()
                })
                .await;
            this.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(status) => {
                        view.status = Some(status);
                        view.notice = view.pending_notice.take();
                    }
                    Err(error) => {
                        if matches!(
                            &error,
                            ClientError::Api { code, .. }
                                if code == "unknown_device" || code == "revoked_device"
                        ) {
                            view.config.device_id = None;
                            let _ = config::save(&view.config);
                            view.screen = Screen::Welcome;
                        }
                        view.notice = Some(friendly_error(&error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn submit_pairing(&mut self, _: &SubmitPairing, _window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Pair => self.pair_clicked(cx),
            Screen::ConnectFansly => self.connect_fansly(cx),
            Screen::ConnectOnlyFans => self.connect_onlyfans(cx),
            _ => {}
        }
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tray::set_tone(self.tray_tone());
        tray::set_status(self.tray_status_text());
        if self.last_screen != self.screen {
            self.last_screen = self.screen;
            self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        }
        if take_tray_hint() {
            self.notice = Some(
                "Orbiobot is still running in the tray. Use Quit in the tray menu or the window to stop syncing."
                    .into(),
            );
        }
        if !self.demo && self.config.check_for_updates && !self.update_checked {
            self.update_checked = true;
            let now = unix_now();
            let due = self.config.last_update_check == 0
                || now - self.config.last_update_check >= 24 * 3600;
            if due {
                self.check_for_update(cx, false);
            }
        }
        if !self.demo && !self.update_loop_started {
            self.update_loop_started = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(24 * 3600))
                        .await;
                    if this
                        .update(cx, |view, cx| {
                            if view.config.check_for_updates {
                                view.check_for_update(cx, false);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if self.needs_status && !self.busy {
            self.needs_status = false;
            self.refresh_status(cx);
        }
        if self.needs_fansly_focus {
            self.needs_fansly_focus = false;
            let handle = self.fansly_input.read(cx).focus_handle(cx);
            window.focus(&handle);
        }
        if self.needs_onlyfans_focus {
            self.needs_onlyfans_focus = false;
            let handle = self.onlyfans_input.read(cx).focus_handle(cx);
            window.focus(&handle);
        }
        if !self.sync_loop_started {
            self.sync_loop_started = true;
            let interval = self.sync_interval.clone();
            cx.spawn(async move |this, cx| {
                // Sync once on launch, then on the configured interval.
                if this.update(cx, |view, cx| view.sync_now(cx, true)).is_err() {
                    return;
                }
                loop {
                    let minutes = interval.load(Ordering::Relaxed).max(5);
                    cx.background_executor()
                        .timer(Duration::from_secs(minutes * 60))
                        .await;
                    if this.update(cx, |view, cx| view.sync_now(cx, true)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }

        let viewport = window.viewport_size();
        let pad = if viewport.width < px(640.0) {
            px(16.0)
        } else {
            px(24.0)
        };
        let top = if viewport.height < px(760.0) {
            px(24.0)
        } else {
            px(38.0)
        };

        let content = match self.screen {
            Screen::Welcome => self.welcome(cx).into_any_element(),
            Screen::GetCode => self.get_code(cx).into_any_element(),
            Screen::Pair => self.pair(cx).into_any_element(),
            Screen::Status => self.status_screen(cx).into_any_element(),
            Screen::ChoosePlatform => self.choose_platform(cx).into_any_element(),
            Screen::ConnectFansly => self.connect_fansly_screen(cx).into_any_element(),
            Screen::ConnectOnlyFans => self.connect_onlyfans_screen(cx).into_any_element(),
            Screen::Settings => self.settings_screen(cx).into_any_element(),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::BG)
            .text_color(theme::TEXT)
            .p(pad)
            .on_action(cx.listener(Self::submit_pairing))
            .child(self.header())
            .children(self.update_banner(cx))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from("main-scroll")))
                    .mt(top)
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .track_scroll(&self.scroll_handle)
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .pb(px(16.0))
                            .flex()
                            .justify_center()
                            .child(content),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(text::SMALL)
                    .text_color(theme::MUTED_DIM)
                    .child(format!("Version {}", crate::version::VERSION))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from("footer-settings")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _event, _window, cx| {
                                        this.screen = Screen::Settings;
                                        this.notice = None;
                                        cx.notify();
                                    }))
                                    .child("Settings"),
                            )
                            .child("Desktop"),
                    ),
            )
    }
}

fn dashboard_url(config: &AppConfig) -> String {
    format!("{}/dashboard", site_url(config))
}

fn devices_url(config: &AppConfig) -> String {
    format!("{}/dashboard/settings/devices", site_url(config))
}

fn site_url(config: &AppConfig) -> &str {
    config
        .api_base_url
        .split("/api/v1")
        .next()
        .unwrap_or(&config.api_base_url)
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "Desktop".to_string())
}

fn fansly_client() -> FanslyClient {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("ORBIOBOT_FANSLY_BASE") {
        return FanslyClient::with_base_url(base);
    }
    FanslyClient::new()
}

fn onlyfans_client(session: OnlyFansSession) -> OnlyFansClient {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("ORBIOBOT_ONLYFANS_BASE") {
        return OnlyFansClient::with_base_url(session, base);
    }
    OnlyFansClient::new(session)
}

fn detail_row(label: &'static str, value: &str) -> impl IntoElement {
    div()
        .mt_2()
        .flex()
        .justify_between()
        .gap_4()
        .text_size(text::SMALL)
        .child(div().text_color(theme::MUTED).child(label))
        .child(div().text_color(theme::TEXT).child(value.to_string()))
}

fn system_notify(title: &str, body: &str) {
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .arg("-a")
            .arg("Orbiobot")
            .arg(title)
            .arg(body)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            body.replace('"', "'"),
            title.replace('"', "'")
        );
        let _ = std::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let title = title.replace('\'', "''");
        let body = body.replace('\'', "''");
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
             $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $text = $xml.GetElementsByTagName('text'); \
             $text.Item(0).AppendChild($xml.CreateTextNode('{title}')) | Out-Null; \
             $text.Item(1).AppendChild($xml.CreateTextNode('{body}')) | Out-Null; \
             $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Orbiobot Desktop').Show($toast)"
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn();
    }
}

fn open_folder(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
}

fn demo_status() -> StatusResponse {
    let now = unix_now();
    StatusResponse {
        device_id: "demo-device".into(),
        name: "Demo computer".into(),
        os: std::env::consts::OS.into(),
        app_version: crate::version::VERSION.into(),
        paired_at: now - 3600,
        last_seen_at: now,
        last_sync_at: now - 120,
        revoked: false,
        server_time: now,
        next_sync_after: now + 900,
        connections: vec![
            ConnectionStatus {
                info: ConnectionInfo {
                    platform: "fansly".into(),
                    creator_platform_id: Some("demo-fansly".into()),
                    creator_username: Some("demo_creator".into()),
                    sync_enabled: true,
                    verified: true,
                    last_sync_at: now - 120,
                    last_error: None,
                },
                follows: 1284,
                subscriptions: 312,
                tiers: 4,
            },
            ConnectionStatus {
                info: ConnectionInfo {
                    platform: "onlyfans".into(),
                    creator_platform_id: Some("demo-onlyfans".into()),
                    creator_username: Some("demo_creator_of".into()),
                    sync_enabled: true,
                    verified: true,
                    last_sync_at: now - 240,
                    last_error: None,
                },
                follows: 842,
                subscriptions: 97,
                tiers: 0,
            },
        ],
    }
}

struct SyncSummary {
    platform: String,
    username: String,
    follows: i64,
    subscriptions: i64,
    tiers: i64,
}

fn sync_fansly_task(
    token: String,
    base: String,
    identity: DeviceIdentity,
    device_id: String,
) -> Result<SyncSummary, String> {
    let client = fansly_client().with_token(token);
    let account = client
        .account()
        .map_err(|error| friendly_platform_error(&error))?;
    let followers = client
        .followers(&account.platform_user_id)
        .map_err(|error| friendly_platform_error(&error))?;
    let subscriptions = client
        .subscribers()
        .map_err(|error| friendly_platform_error(&error))?;
    let (tiers, tiers_ok) = match client.tiers(&account.platform_user_id) {
        Ok(tiers) => (tiers, true),
        Err(_) => (Vec::new(), false),
    };
    let request = SyncRequest::new(
        new_snapshot_id(),
        &account,
        Capabilities {
            followers: true,
            subscribers: true,
            tiers: tiers_ok,
        },
        unix_now(),
        followers,
        subscriptions,
        tiers,
    );
    let api = DeviceClient::new(base, identity, Some(device_id))
        .map_err(|error| friendly_error(&error))?;
    let response = api
        .sync_with_retry(&request)
        .map_err(|error| friendly_error(&error))?;
    Ok(SyncSummary {
        platform: "fansly".into(),
        username: account.username,
        follows: response.follows,
        subscriptions: response.subscriptions,
        tiers: response.tiers,
    })
}

fn connect_onlyfans_task(
    raw: String,
    base: String,
    identity: DeviceIdentity,
    device_id: String,
) -> Result<ConnectOutcome, String> {
    let session =
        OnlyFansSession::parse_curl(&raw).map_err(|error| friendly_onlyfans_error(&error))?;
    let session_json = session
        .to_json()
        .map_err(|error| friendly_onlyfans_error(&error))?;
    let mut store = secrets::KeyringStore::default();
    store.set(secrets::ONLYFANS_SESSION, session_json.clone());
    let keychain_ok =
        store.get(secrets::ONLYFANS_SESSION).as_deref() == Some(session_json.as_str());
    let summary = sync_onlyfans_task(session_json, base, identity, device_id)?;
    Ok(ConnectOutcome {
        summary,
        keychain_ok,
    })
}

fn sync_onlyfans_task(
    session_json: String,
    base: String,
    identity: DeviceIdentity,
    device_id: String,
) -> Result<SyncSummary, String> {
    let session = OnlyFansSession::from_json(&session_json)
        .map_err(|error| friendly_onlyfans_error(&error))?;
    let client = onlyfans_client(session);
    let account = client
        .me()
        .map_err(|error| friendly_onlyfans_error(&error))?;
    let fans = client
        .active_subscribers()
        .map_err(|error| friendly_onlyfans_error(&error))?;
    let request = SyncRequest::new(
        new_snapshot_id(),
        &account,
        Capabilities {
            followers: true,
            subscribers: true,
            tiers: false,
        },
        unix_now(),
        fans.follows,
        fans.subscriptions,
        Vec::new(),
    );
    let api = DeviceClient::new(base, identity, Some(device_id))
        .map_err(|error| friendly_error(&error))?;
    let response = api
        .sync_with_retry(&request)
        .map_err(|error| friendly_error(&error))?;
    Ok(SyncSummary {
        platform: "onlyfans".into(),
        username: account.username,
        follows: response.follows,
        subscriptions: response.subscriptions,
        tiers: response.tiers,
    })
}

struct SyncReport {
    summaries: Vec<SyncSummary>,
    errors: Vec<(String, String)>,
}

fn sync_all_task(
    fansly: Option<String>,
    onlyfans: Option<String>,
    base: String,
    identity: DeviceIdentity,
    device_id: String,
) -> Result<SyncReport, String> {
    if fansly.is_none() && onlyfans.is_none() {
        return Err("Connect Fansly or OnlyFans first.".to_string());
    }
    let mut report = SyncReport {
        summaries: Vec::new(),
        errors: Vec::new(),
    };
    if let Some(token) = fansly {
        match sync_fansly_task(token, base.clone(), identity.clone(), device_id.clone()) {
            Ok(summary) => report.summaries.push(summary),
            Err(message) => report.errors.push(("fansly".into(), message)),
        }
    }
    if let Some(session) = onlyfans {
        match sync_onlyfans_task(session, base, identity, device_id) {
            Ok(summary) => report.summaries.push(summary),
            Err(message) => report.errors.push(("onlyfans".into(), message)),
        }
    }
    Ok(report)
}

struct ConnectOutcome {
    summary: SyncSummary,
    keychain_ok: bool,
}

fn connect_fansly_task(
    raw: String,
    base: String,
    identity: DeviceIdentity,
    device_id: String,
) -> Result<ConnectOutcome, String> {
    let fansly = fansly_client();
    let claim = fansly
        .claim_management_session(&raw)
        .map_err(|error| friendly_onlyfans_error(&error))?;

    let mut store = secrets::KeyringStore::default();
    store.set(secrets::FANSLY_SESSION, claim.token.clone());
    let keychain_ok = store.get(secrets::FANSLY_SESSION).as_deref() == Some(claim.token.as_str());

    let summary = sync_fansly_task(claim.token, base, identity, device_id)?;
    Ok(ConnectOutcome {
        summary,
        keychain_ok,
    })
}

fn friendly_platform_error(error: &PlatformError) -> String {
    match error {
        PlatformError::InvalidClaim => {
            "That doesn't look like a Fansly Management Session link. Copy the full link and try again.".to_string()
        }
        PlatformError::InvalidSession | PlatformError::Unsuccessful => {
            "That Fansly session has already been used or expired. Create a new one and try again.".to_string()
        }
        PlatformError::NotCreator => {
            "This Fansly account doesn't have creator access. Log in with your creator account and try again.".to_string()
        }
        PlatformError::Network(_) => {
            "Can't reach Fansly right now. Check your connection and try again.".to_string()
        }
        PlatformError::RateLimited => {
            "Fansly is rate limiting this computer. Wait a minute, then try again.".to_string()
        }
        PlatformError::Http { status, .. } if *status == 401 || *status == 403 => {
            "Fansly rejected that session. Create a new one and try again.".to_string()
        }
        PlatformError::Http { status, .. } if *status == 429 => {
            "Fansly is rate limiting this computer. Wait a minute, then try again.".to_string()
        }
        _ => "Fansly returned an unexpected response. Try again or update the app.".to_string(),
    }
}

fn friendly_onlyfans_error(error: &PlatformError) -> String {
    match error {
        PlatformError::InvalidClaim => {
            "That doesn't look like an OnlyFans request. Copy the me request as cURL and try again.".to_string()
        }
        PlatformError::NotCreator => {
            "This is a fan account. Log in with your creator account and copy the request again.".to_string()
        }
        PlatformError::InvalidSession | PlatformError::Unsuccessful => {
            "That session didn't work. Reload OnlyFans, copy the me request again, and paste the new cURL.".to_string()
        }
        PlatformError::Network(_) => {
            "Can't reach OnlyFans right now. Check your connection and try again.".to_string()
        }
        PlatformError::RateLimited => {
            "OnlyFans is rate limiting this computer. Wait a minute, then try again.".to_string()
        }
        PlatformError::Http { status, .. } if *status == 401 || *status == 403 => {
            "That session didn't work. Reload OnlyFans, copy the me request again, and paste the new cURL.".to_string()
        }
        PlatformError::Http { status, .. } if *status == 429 => {
            "OnlyFans is rate limiting this computer. Wait a minute, then try again.".to_string()
        }
        _ => "OnlyFans returned an unexpected response. Try again or update the app.".to_string(),
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn friendly_error(error: &ClientError) -> String {
    match error {
        ClientError::Api { message, .. } => message.clone(),
        ClientError::Transport(_) => {
            "Can't reach Orbiobot. Check your connection and try again.".to_string()
        }
        ClientError::Decode(_) => {
            "Orbiobot sent an unexpected response. Try again or update the app.".to_string()
        }
        ClientError::NotPaired => "Pair this computer first.".to_string(),
        ClientError::Config(message) => message.clone(),
        ClientError::Signing => {
            "Couldn't sign the request. Restart the app and try again.".to_string()
        }
    }
}

fn ago(timestamp: i64) -> String {
    if timestamp <= 0 {
        return "never".to_string();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let seconds = (now - timestamp).max(0);
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} minutes ago", seconds / 60),
        3600..=86399 => format!("{} hours ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86400),
    }
}
