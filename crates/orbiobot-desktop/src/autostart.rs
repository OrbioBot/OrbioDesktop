//! Optional "launch at login" support. Uses the current executable path, so
//! it follows wherever the binary actually lives.

use auto_launch::{AutoLaunch, AutoLaunchBuilder, MacOSLaunchMode};

fn builder() -> Option<AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.to_string_lossy().to_string();
    AutoLaunchBuilder::new()
        .set_app_name("Orbiobot Desktop")
        .set_app_path(&exe)
        .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
        .build()
        .ok()
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let launch = builder().ok_or("could not resolve this app's executable path")?;
    if enabled {
        launch
            .enable()
            .map_err(|error| format!("could not enable launch at login: {error}"))
    } else {
        launch
            .disable()
            .map_err(|error| format!("could not disable launch at login: {error}"))
    }
}
