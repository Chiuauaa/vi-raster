//! The title's output fitted to the monitor: without `VICTORY_OUTPUT` and
//! `VICTORY_DISPLAY_MODE`, VIctory reports 3840x2160 to the title and the
//! title makes its render targets for a 4K output whatever the monitor is
//! (run 3 on a 720p monitor: card memory full at world entry). `run` now
//! sets both to the largest of the title's modes that fits the monitor.

use std::ffi::OsString;

use super::steps::Env;

pub const OUTPUT: &str = "VICTORY_OUTPUT";
pub const DISPLAY_MODE: &str = "VICTORY_DISPLAY_MODE";

/// The sizes the title has a display mode for (`victory-loader`'s `resolution::MODES`), smallest first.
pub const TITLE_MODES: [(u32, u32); 5] = [(1280, 720), (1664, 936), (1920, 1080), (2560, 1440), (3840, 2160)];

/// The largest title mode no wider and no taller than `screen`; the smallest
/// one if none fits.
pub fn best_mode(screen: (u32, u32)) -> (u32, u32) {
    TITLE_MODES
        .iter()
        .rev()
        .find(|(w, h)| *w <= screen.0 && *h <= screen.1)
        .copied()
        .unwrap_or(TITLE_MODES[0])
}

/// The primary monitor's size, as Windows (or Wine) reports it.
#[cfg(windows)]
pub fn screen_size() -> Option<(u32, u32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: plain queries without arguments to check.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

#[cfg(not(windows))]
pub fn screen_size() -> Option<(u32, u32)> {
    None
}

/// Adds `VICTORY_OUTPUT` and `VICTORY_DISPLAY_MODE` for `screen` unless one
/// of them is set already: in `env` (a profile, `--override`) or in
/// `inherited` (the caller's environment). Returns the size set.
pub fn fit_output(env: &mut Env, screen: Option<(u32, u32)>, inherited: impl Fn(&str) -> bool) -> Option<(u32, u32)> {
    let set = |name: &str| env.iter().any(|(k, _)| k == name) || inherited(name);
    if set(OUTPUT) || set(DISPLAY_MODE) {
        return None;
    }
    let (w, h) = best_mode(screen?);
    let size = OsString::from(format!("{w}x{h}"));
    env.push((OUTPUT.to_string(), size.clone()));
    env.push((DISPLAY_MODE.to_string(), size));
    Some((w, h))
}
